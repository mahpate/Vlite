//! feature-aca-ha ITEM-019: a reader that follows the writer's archived,
//! verified checkpoints. The reader serves one private follower file
//! read-only while it advances a second one; a verified, advanced file is
//! opened read-only and swapped in under the database write lock, so a read
//! sees either the old generation or the new one, never a partial apply.
//! An authoritative, nonregressing full baseline can replace the active set
//! in the same claim or a later epoch with the same installation/scope/lineage:
//! prepare and verify only the unserved slot, recheck authority, then swap
//! and release the old pin. Refusals preserve the served copy and can retry.
//! Strict receipt-bound enrollment remains claim-scoped. Follower identity
//! advances with the swap; a restart re-enrolls against current authority.

#[cfg(test)]
use std::sync::Arc;
use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use axum::http::StatusCode;
use serde_json::json;

use super::{ApiError, Service, log_stderr};
use crate::Database;

pub(in crate::server) mod closure;
pub(in crate::server) mod enrollment;
mod follower;
pub(in crate::server) mod no_readers;
/// Names [`ReaderApply::step`]'s outcome for the connected installer test.
#[cfg(all(test, target_os = "linux"))]
pub(in crate::server) use follower::Step;
pub(in crate::server) use follower::pin_reason;
#[allow(unused_imports)] // Named API for sibling handoff producers.
pub use follower::{EnrollmentHead, EnrollmentTarget};
pub use follower::{ReaderApply, ReaderApplyConfig};

/// The local time source a reader ages its confirmations with.
#[derive(Clone)]
pub(super) enum Clock {
    /// Time since a fixed origin, `None` when unreadable: the local
    /// freshness clock (ITEM-020), which on Linux counts a reported suspend.
    System(fn() -> Option<Duration>),
    /// Test-only: nanoseconds set explicitly by the test.
    #[cfg(test)]
    Manual(Arc<AtomicU64>),
}

impl Clock {
    pub(super) fn system() -> Self {
        Self::System(super::freshness_clock::now)
    }

    /// Elapsed time since the origin, `None` when it cannot be read.
    fn now(&self) -> Option<Duration> {
        match self {
            Self::System(read) => read(),
            #[cfg(test)]
            Self::Manual(nanos) => Some(Duration::from_nanos(nanos.load(Ordering::SeqCst))),
        }
    }

    /// Test-only: sets a manual clock to `at` since its origin.
    #[cfg(test)]
    pub(super) fn set(&self, at: Duration) {
        match self {
            Self::Manual(nanos) => {
                nanos.store(u64::try_from(at.as_nanos()).unwrap(), Ordering::SeqCst);
            }
            Self::System(_) => panic!("not a manual clock"),
        }
    }
}

/// Fixed-size identity for the exact pin acquired with an installed set.
/// Retired pins can have the same owner, even on the same set after restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(super) struct PinnedSet([u8; 32]);

impl PinnedSet {
    pub(super) fn new(set: &str, pin: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self(
            Sha256::new()
                .chain_update(set)
                .chain_update([0])
                .chain_update(pin)
                .finalize()
                .into(),
        )
    }
}

/// One coherent local confirmation: the served generation was at
/// `sequence` (stamped with `epoch`) as of `anchor`, a local monotonic
/// instant sampled before the authoritative read that confirmed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Observation {
    sequence: u64,
    epoch: Option<u64>,
    /// Identifies the installed archive even across equal-sequence rollovers.
    pub(super) pinned: Option<PinnedSet>,
    /// `None` while what is served was never confirmed current.
    anchor: Option<Duration>,
    /// Keep the previous anchor as a clock floor, not an admission grant,
    /// while a strict follower rechecks the newly installed generation.
    pending_recheck: bool,
    /// Wall time of the confirming step, for diagnostics only; 0 when
    /// never confirmed.
    wall_unix_ms: u64,
}

impl Observation {
    pub(super) fn position(self) -> (u64, Option<u64>, Option<PinnedSet>) {
        (self.sequence, self.epoch, self.pinned)
    }
}

/// The freshness of one observation, computed once and shared by
/// readiness, admission, status and response headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Freshness {
    /// The served sequence; 0 before the first confirmation.
    pub(super) sequence: u64,
    pub(super) epoch: Option<u64>,
    /// Local milliseconds since the anchor, rounded up; `None` before the
    /// first confirmation or when the local clock cannot age it.
    pub(super) age_ms: Option<u64>,
    pub(super) stale: bool,
}

/// Apply progress shared by every clone and generation of one reader.
pub(super) struct Progress {
    clock: Clock,
    /// ACA revision and the exact owner used for isolated reader pins.
    pub(super) serving_replica: Option<(String, String)>,
    /// Set once when applying stops for good; only a restart re-enrolls.
    failed: Mutex<Option<String>>,
    /// The last published confirmation; replaced as a whole so sequence,
    /// epoch and anchor are always read together.
    observed: Mutex<Option<Observation>>,
    /// The configured staleness bound in milliseconds; 0 until set.
    bound_ms: AtomicU64,
}

impl Default for Progress {
    fn default() -> Self {
        Self::with_clock(Clock::system())
    }
}

impl Progress {
    pub(super) fn with_clock(clock: Clock) -> Self {
        Self {
            clock,
            serving_replica: None,
            failed: Mutex::default(),
            observed: Mutex::default(),
            bound_ms: AtomicU64::default(),
        }
    }

    /// Test-only: a progress on a manual clock reading `start_ms`.
    #[cfg(test)]
    pub(super) fn manual(start_ms: u64) -> Self {
        Self::with_clock(Self::manual_clock(start_ms))
    }

    #[cfg(test)]
    pub(super) fn manual_clock(start_ms: u64) -> Clock {
        Clock::Manual(Arc::new(AtomicU64::new(start_ms * 1_000_000)))
    }

    /// Test-only: sets a manual clock to `at` since its origin.
    #[cfg(test)]
    pub(super) fn set_clock(&self, at: Duration) {
        self.clock.set(at);
    }

    #[cfg(test)]
    pub(super) fn set_clock_ms(&self, ms: u64) {
        self.set_clock(Duration::from_millis(ms));
    }

    /// Stops applying; readiness fails from now on. The first reason wins.
    pub(super) fn fail(&self, reason: String) {
        let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
        if failed.is_none() {
            log_stderr(
                "error",
                "reader_apply",
                json!({"event":"reader_apply_failed","reason":reason}).to_string(),
            );
            *failed = Some(reason);
        }
    }

    pub(super) fn failure(&self) -> Option<String> {
        self.failed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Samples the local clock as the anchor of a confirmation that is
    /// about to start; `None` when the clock cannot be read.
    pub(super) fn sample(&self) -> Option<Duration> {
        self.clock.now()
    }

    /// Publishes that the served generation is at `sequence`, stamped with
    /// `epoch`, as of `anchor` (from [`Self::sample`], taken before the
    /// confirming read). Call only after the generation is served. Refuses
    /// an anchor ahead of the clock or behind the published one.
    pub(super) fn publish(
        &self,
        sequence: u64,
        epoch: Option<u64>,
        anchor: Duration,
        wall_unix_ms: u64,
    ) -> bool {
        self.publish_generation(sequence, epoch, anchor, wall_unix_ms, None)
    }

    /// Supply a new set only on enrollment or replacement. Confirmations
    /// and incremental checkpoints retain their installed set.
    fn publish_generation(
        &self,
        sequence: u64,
        epoch: Option<u64>,
        anchor: Duration,
        wall_unix_ms: u64,
        replacement: Option<PinnedSet>,
    ) -> bool {
        let mut observed = self.observed.lock().unwrap_or_else(PoisonError::into_inner);
        if self.clock.now().is_none_or(|now| anchor > now)
            || observed.is_some_and(|previous| previous.anchor > Some(anchor))
        {
            return false;
        }
        *observed = Some(Observation {
            sequence,
            epoch,
            pinned: replacement.or_else(|| observed.and_then(|previous| previous.pinned)),
            anchor: Some(anchor),
            pending_recheck: false,
            wall_unix_ms,
        });
        true
    }

    /// Records the first served `sequence` and `epoch` when they confirm no
    /// freshness (a recovering authority's frozen base): the position and
    /// stamp are kept, but the age stays unknown until a later step
    /// publishes a confirmation. Call only on a progress with nothing
    /// recorded yet.
    fn record_unconfirmed(&self, sequence: u64, epoch: Option<u64>, pinned: PinnedSet) {
        *self.observed.lock().unwrap_or_else(PoisonError::into_inner) = Some(Observation {
            sequence,
            epoch,
            pinned: Some(pinned),
            anchor: None,
            pending_recheck: false,
            wall_unix_ms: 0,
        });
    }

    /// Records a newly served `sequence` and `epoch` that do not confirm
    /// freshness (a recovering authority): the earlier anchor is kept.
    pub(super) fn hold(&self, sequence: u64, epoch: Option<u64>) -> bool {
        self.set_position(sequence, epoch, false, None)
    }

    fn set_position(
        &self,
        sequence: u64,
        epoch: Option<u64>,
        pending_recheck: bool,
        replacement: Option<PinnedSet>,
    ) -> bool {
        let mut observed = self.observed.lock().unwrap_or_else(PoisonError::into_inner);
        match observed.as_mut() {
            Some(observation) => {
                observation.sequence = sequence;
                observation.epoch = epoch;
                observation.pinned = replacement.or(observation.pinned);
                // Only a successful confirmation can clear a pending check.
                observation.pending_recheck |= pending_recheck;
                true
            }
            None => false,
        }
    }

    /// The last published confirmation, read as one unit.
    pub(super) fn observation(&self) -> Option<Observation> {
        *self.observed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Ages `observed` on the local clock now. Beyond a non-zero bound, an
    /// unknown age (none yet, or a clock below the anchor) is stale.
    pub(super) fn freshness(&self, observed: Option<Observation>) -> Freshness {
        let age_ms = observed
            .filter(|o| !o.pending_recheck)
            .and_then(|observation| {
                let age = self.clock.now()?.checked_sub(observation.anchor?)?;
                u64::try_from(age.as_nanos().div_ceil(1_000_000)).ok()
            });
        let bound = self.bound();
        Freshness {
            sequence: observed.map_or(0, |observation| observation.sequence),
            epoch: observed.and_then(|observation| observation.epoch),
            age_ms,
            stale: bound > 0 && age_ms.is_none_or(|age| age > bound),
        }
    }

    /// The served sequence and the wall time (diagnostic only) of the step
    /// that last confirmed it current, 0 when none did.
    pub(super) fn applied(&self) -> (u64, u64) {
        self.observation().map_or((0, 0), |observation| {
            (observation.sequence, observation.wall_unix_ms)
        })
    }

    /// Sets the staleness bound (ITEM-020): beyond it the reader fails
    /// readiness and refuses reads.
    pub(super) fn set_bound(&self, bound_ms: u64) {
        self.bound_ms.store(bound_ms, Ordering::SeqCst);
    }

    /// The staleness bound in milliseconds; 0 when none is set.
    pub(super) fn bound(&self) -> u64 {
        self.bound_ms.load(Ordering::SeqCst)
    }

    /// Test-only: the epoch a reader stamps, `None` without an authority.
    /// Production reads it with the rest of an observation, so a stamp is
    /// never paired with another generation's sequence or age (ITEM-021).
    #[cfg(test)]
    pub(super) fn epoch(&self) -> Option<u64> {
        self.observation().and_then(|observation| observation.epoch)
    }
}
/// Readiness answer of a reader that stopped applying. The reason is kept
/// in the log; positions it may name are not part of the response.
pub(super) fn failed() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "reader_apply_failed",
        "this reader stopped following the writer's archive and needs a re-seed; restart it to enroll again",
    )
}

impl Service {
    /// Attaches archive freshness and failure admission to this reader.
    pub fn with_reader_apply(mut self, apply: &ReaderApply) -> Self {
        if apply
            .binding_generation()
            .is_some_and(|generation| generation != self.binding_generation())
        {
            apply
                .progress()
                .fail("reader Service binding generation differs from strict enrollment".into());
        }
        self.reader = Some(apply.progress());
        self
    }

    /// The readiness refusal of a reader that stopped applying, if any.
    pub(super) fn reader_failure(&self) -> Option<ApiError> {
        self.reader
            .as_ref()
            .and_then(|progress| progress.failure())
            .map(|_| failed())
    }

    /// Replaces the served read-only database with `next`, a read-only
    /// handle on an advanced copy of the same file family. The swap holds
    /// the database write lock only for the exchange; the retired handle is
    /// closed afterwards, which releases its shared file lock so its file
    /// can be advanced again. A refused `next` is closed and the served
    /// generation is kept.
    #[cfg(test)]
    pub(super) fn swap_reader_generation(&self, next: Database) -> std::io::Result<()> {
        self.swap_reader_generation_with(next, || {})
    }

    fn swap_reader_generation_with(
        &self,
        next: Database,
        publish: impl FnOnce(),
    ) -> std::io::Result<()> {
        let refusal = if !next.is_read_only() {
            Some("the new generation is not read-only")
        } else if next.is_encrypted() != self.encryption_key.is_some() {
            Some("the new generation's encryption differs from the service")
        } else if self.lineage.is_none() || next.lineage() != self.lineage {
            Some("the new generation has another lineage")
        } else if next.format_version() != self.format_version {
            Some("the new generation has another format version")
        } else if next.is_graph_enabled() != self.graph_enabled {
            Some("the new generation has another graph setting")
        } else {
            None
        };
        if let Some(reason) = refusal {
            return refuse(next, reason);
        }
        let previous = {
            let mut owner = self
                .database
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            match owner.as_mut() {
                Some(current)
                    if current.is_read_only()
                        && (current.is_encrypted(), current.encryption_key_id())
                            != (next.is_encrypted(), next.encryption_key_id()) =>
                {
                    Err((next, "the new generation has another encryption key"))
                }
                Some(current) if current.is_read_only() => {
                    let previous = std::mem::replace(current, next);
                    publish();
                    Ok(previous)
                }
                Some(_) => Err((next, "the served database is writable")),
                None => Err((next, "the database is closed")),
            }
        };
        match previous {
            Ok(previous) => {
                // Replacement has committed. A cleanup error must not make
                // the follower discard the pin of the now-served generation.
                if let Err(error) = previous.close() {
                    log_stderr(
                        "error",
                        "reader_apply",
                        json!({"event":"reader_apply_previous_close_failed","reason":error.to_string()}).to_string(),
                    );
                }
                Ok(())
            }
            Err((next, reason)) => refuse(next, reason),
        }
    }
}

/// Closes a refused generation outside the database lock.
fn refuse(next: Database, reason: &str) -> std::io::Result<()> {
    let _ = next.close();
    Err(std::io::Error::other(format!(
        "reader generation swap refused: {reason}"
    )))
}

#[cfg(test)]
pub(in crate::server) mod tests {
    use std::{path::Path, sync::Arc};

    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    use super::enrollment::tests::setup_strict_ha;
    use super::{PinnedSet, Progress, ReaderApply, ReaderApplyConfig, follower::Step};
    use crate::server::{
        cloud_backup::{
            self as cloud, PinKind, Record, SetState,
            fake::{Fault, Op},
        },
        cloud_recovery::tests::{Env, checkpoint, puts, setup},
    };
    use crate::{
        Database,
        server::{ServeMode, Service, router},
    };

    fn config(env: &Env) -> ReaderApplyConfig {
        ReaderApplyConfig {
            target_file: env.dir.path().join("target.json"),
            shared_key_file: None,
            follower_dir: env.dir.path().join("followers"),
            capacity_bytes: cloud::MAX_DATABASE_BYTES,
            staleness_bound_ms: 30_000,
            poll_interval_ms: 10_000,
            isolated_pins: false,
            enrollment_target: None,
            encryption_key: None,
        }
    }

    fn enroll(env: &Env) -> ReaderApply {
        ReaderApply::enroll_with(env.sets.clone(), config(env), "replica", 1_000)
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
    }

    fn strict_config(env: &Env) -> ReaderApplyConfig {
        let mut config = config(env);
        config.isolated_pins = true;
        let target = serde_json::json!({
            "account": "archive", "container": "data", "coordination_container": "coordination",
            "prefix": "vlite/prod/"
        });
        let bytes = serde_json::to_vec(&target).unwrap();
        std::fs::write(&config.target_file, &bytes).unwrap();
        let observed = env.sets.read_authority().unwrap().unwrap();
        let claim_name = crate::server::writer_authority::image::coordination_name(
            "vlite/prod/",
            observed.record.epoch,
            "claim.json",
        );
        if env.meta.raw(&claim_name).is_none() {
            super::enrollment::tests::publish(env, &bytes);
        }
        config.enrollment_target = Some(
            super::enrollment::verify(&env.sets, "vlite/prod/", &bytes, Default::default())
                .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
                .target()
                .clone(),
        );
        config
    }

    fn strict_attempt(
        env: &Env,
        config: ReaderApplyConfig,
    ) -> Result<ReaderApply, super::ApiError> {
        ReaderApply::enroll_clocked(
            env.sets.clone(),
            config,
            "strict-replica",
            1_000,
            super::Clock::Manual(Arc::new(std::sync::atomic::AtomicU64::new(1_000_000_000))),
        )
    }

    #[test]
    fn strict_enroll_requires_pin_release_even_without_a_stale_pin() {
        let (env, _, _) = setup_strict_ha();
        let peer = env
            .sets
            .pin_reader(&env.set_id, "reader-apply:peer", 1)
            .unwrap();
        for name in ["reader-a", "reader-b"] {
            let file = slot(&env, name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"untouched").unwrap();
        }
        let attempt = || {
            ReaderApply::enroll_clocked(
                cloud::fake::reader_view(&env.meta, &env.data, "vlite/prod/"),
                strict_config(&env),
                "strict-replica",
                1_000,
                Progress::manual_clock(1_000),
            )
        };
        env.meta
            .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 2);
        let mut debt = None;
        for _ in 0..2 {
            let err = attempt().err().expect("pin delete is not effective");
            assert_eq!(err.code, "cloud_store_failed");
            for name in ["reader-a", "reader-b"] {
                assert_eq!(std::fs::read(slot(&env, name)).unwrap(), b"untouched");
            }
            let pins = env.sets.reader_pins().unwrap();
            assert_eq!(pins.len(), 2);
            let own = pins.iter().find(|(_, p)| p.id != peer.id).unwrap();
            assert_eq!(own.1.reason, super::pin_reason("strict-replica"));
            assert_eq!(debt.get_or_insert(own.1.id.clone()), &own.1.id);
        }
        let apply = attempt().unwrap();
        assert_eq!(apply.progress().applied(), (4, 1_000));
        let pins = env.sets.reader_pins().unwrap();
        assert_eq!(pins.len(), 2);
        assert!(pins.iter().all(|(_, p)| Some(&p.id) != debt.as_ref()));
        apply.stop();
        assert_eq!(
            env.sets.reader_pins().unwrap(),
            [(env.set_id.clone(), peer)]
        );
    }

    #[test]
    fn strict_enroll_rechecks_the_installed_pin_after_fetch() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let sets = env.sets.clone();
        env.data.hook(Op::Get, "/objects/", move || {
            let (set, pin) = sets.reader_pins().unwrap().pop().unwrap();
            sets.release_reader(&set, &pin.id).unwrap();
        });
        assert!(strict_attempt(&env, config).is_err());
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(!slot(&env, "reader-a").exists());
    }

    #[test]
    fn strict_poll_requires_the_exact_isolated_operation_pin() {
        for case in ["owner", "operator", "id", "array", "unknown"] {
            let (env, _, _) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
            let name = format!("vlite/prod/reader-pins/{set}/{}.json", pin.id);
            let mut body = serde_json::to_value(&pin).unwrap();
            match case {
                "owner" => body["reason"] = "reader-apply:peer".into(),
                "operator" => body["kind"] = "operator".into(),
                "id" => body["id"] = "pin-0000000000000000".into(),
                "array" => {
                    body = serde_json::json!([pin.id, pin.reason, pin.created_unix_ms, pin.kind]);
                }
                _ => body["unexpected"] = true.into(),
            }
            env.meta.set_raw(&name, &serde_json::to_vec(&body).unwrap());
            apply.progress().set_clock_ms(2_000);
            assert_eq!(apply.step(&service, 2_000), Step::Failed, "{case}");
            assert_eq!(apply.progress().observation(), before);
            assert!(service.reader_failure().is_some());
            apply.stop();
            assert!(env.meta.raw(&name).is_some(), "released a substituted pin");
        }
    }

    #[test]
    fn strict_confirms_only_the_pin_version_it_acquired() {
        for replace_on_release in [false, true] {
            let (env, _, _) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
            let name = format!("vlite/prod/reader-pins/{set}/{}.json", pin.id);
            let bytes = env.meta.raw(&name).unwrap();
            if replace_on_release {
                let meta = env.meta.clone();
                let key = name.clone();
                env.meta
                    .hook(Op::Delete, &name, move || meta.set_raw(&key, &bytes));
            } else {
                env.meta.set_raw(&name, &bytes);
                let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
                let before = apply.progress().observation();
                apply.progress().set_clock_ms(2_000);
                assert_eq!(apply.step(&service, 2_000), Step::Failed);
                assert_eq!(apply.progress().observation(), before);
            }
            apply.stop();
            assert!(env.meta.raw(&name).is_some(), "deleted a replacement pin");
        }
    }

    #[test]
    fn strict_restart_cannot_release_a_replacement_seen_during_the_pin_listing() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let reason = super::pin_reason("strict-replica");
        let mut names = [1, 2].map(|now| {
            let pin = env.sets.pin_reader(&env.set_id, &reason, now).unwrap();
            format!("vlite/prod/reader-pins/{}/{}.json", env.set_id, pin.id)
        });
        names.sort();
        let [first, last] = names;
        let replacement = env.meta.raw(&first).unwrap();
        let key = first.clone();
        let meta = env.meta.clone();
        // The first listed object changes before the last GET finishes.
        env.meta
            .hook(Op::Get, &last, move || meta.set_raw(&key, &replacement));
        assert!(strict_attempt(&env, config).is_err());
        assert!(env.meta.raw(&first).is_some());
        assert!(!slot(&env, "reader-a").exists());
    }

    #[test]
    fn strict_retired_pin_cleanup_keeps_the_acquisition_version() {
        let (env, authority, claim) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
        let name = format!("vlite/prod/reader-pins/{set}/{}.json", pin.id);
        let bytes = env.meta.raw(&name).unwrap();
        publish_rollover(&env, &authority, &claim);
        env.meta.fault(Op::Delete, &name, Fault::Before, 0, 1);
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        assert_eq!(env.sets.reader_pins().unwrap().len(), 2);
        env.meta.set_raw(&name, &bytes);
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        apply.stop();
        assert_eq!(env.sets.reader_pins().unwrap(), [(set, pin)]);
    }

    #[test]
    fn strict_authority_still_has_to_hold_after_reading_the_pin() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        for phase in ["confirm", "before-swap", "after-swap", "rollover", "enroll"] {
            let (env, authority, claim) = setup_strict_ha();
            let config = strict_config(&env);
            let apply =
                (phase != "enroll").then(|| strict_attempt(&env, strict_config(&env)).unwrap());
            if phase == "rollover" {
                publish_rollover(&env, &authority, &claim);
            } else if phase.ends_with("-swap") {
                checkpoint_ha(&env, &authority, &claim, 5..=6);
            }
            let current = authority.read().unwrap();
            let transfer = move || {
                authority
                    .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                    .unwrap();
            };
            let meta = env.meta.clone();
            let pins = "reader-pins/";
            match phase {
                "rollover" | "enroll" => env.data.hook(Op::Get, "/objects/", move || {
                    meta.hook(Op::Get, pins, transfer);
                }),
                "after-swap" => env.meta.hook(Op::Get, pins, move || {
                    meta.hook(Op::Get, pins, transfer);
                }),
                _ => env.meta.hook(Op::Get, pins, transfer),
            }
            let Some(apply) = apply else {
                assert!(strict_attempt(&env, config).is_err());
                assert!(env.sets.reader_pins().unwrap().is_empty());
                continue;
            };
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation().unwrap();
            apply.progress().set_clock_ms(2_000);
            let expected = if phase == "rollover" {
                Step::Retry
            } else {
                Step::Failed
            };
            assert_eq!(apply.step(&service, 2_000), expected, "{phase}");
            let after = apply.progress().observation().unwrap();
            assert_eq!(after.anchor, before.anchor, "{phase}");
            if phase == "after-swap" {
                assert_eq!(after.sequence, 6);
                assert!(apply.progress().freshness(Some(after)).stale);
            } else {
                assert_eq!(after, before);
            }
        }
    }

    #[test]
    fn strict_poll_requires_live_isolated_pin_before_confirmation_or_swap() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        for advanced in [false, true] {
            for missing in [false, true] {
                for legacy_alias in [false, true] {
                    let (env, authority, claim) = setup_strict_ha();
                    let apply = strict_attempt(&env, strict_config(&env)).unwrap();
                    let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
                    let progress = apply.progress();
                    let before = progress.observation().unwrap();
                    let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
                    if legacy_alias {
                        let name = format!("vlite/prod/sets/{set}/record.json");
                        let mut record: Record =
                            serde_json::from_slice(&env.meta.raw(&name).unwrap()).unwrap();
                        record.pins.push(pin.clone());
                        env.meta
                            .set_raw(&name, &serde_json::to_vec(&record).unwrap());
                    }
                    if advanced {
                        checkpoint_ha(&env, &authority, &claim, 5..=6);
                    }
                    if missing {
                        env.sets.release_reader(&set, &pin.id).unwrap();
                    }
                    progress.set_clock_ms(2_000);
                    assert_eq!(
                        apply.step(&service, 2_000),
                        if missing {
                            Step::Failed
                        } else if advanced {
                            Step::Swapped
                        } else {
                            Step::Confirmed
                        },
                        "advanced={advanced}, missing={missing}, legacy_alias={legacy_alias}"
                    );
                    if missing {
                        assert_eq!(progress.observation(), Some(before));
                        let owner = service.database.read().unwrap();
                        assert!(owner.as_ref().unwrap().get(6).unwrap().is_none());
                    } else {
                        let after = progress.observation().unwrap();
                        assert_eq!(after.pinned, before.pinned);
                        assert_eq!(after.sequence, if advanced { 6 } else { 4 });
                        assert_eq!(after.anchor, Some(std::time::Duration::from_millis(2_000)));
                    }
                }
            }
        }
    }

    #[test]
    fn strict_poll_rechecks_isolated_pin_after_checkpoint_io() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        let (env, authority, claim) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let archive = env
            .sets
            .open_archive_ha_at(authority.read().unwrap().record.head.as_ref().unwrap())
            .unwrap();
        let segment = archive
            .checkpoints()
            .last()
            .unwrap()
            .checkpoint
            .segment_sha256
            .clone();
        let sets = env.sets.clone();
        env.data.hook(Op::Get, &segment, move || {
            sets.release_reader(&set, &pin.id).unwrap();
        });
        apply.progress().set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(apply.progress().observation(), before);
        let owner = service.database.read().unwrap();
        assert!(owner.as_ref().unwrap().get(6).unwrap().is_none());
    }

    #[test]
    fn strict_poll_pin_io_retries_without_renewing_and_consumes_sampled_budget() {
        let (env, _, _) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let progress = apply.progress();
        let before = progress.observation();
        let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
        let name = format!("vlite/prod/reader-pins/{set}/{}.json", pin.id);
        env.meta.fault(Op::Get, &name, Fault::Before, 0, 1);
        progress.set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 2_000), Step::Retry);
        assert!(progress.failure().is_none());
        assert_eq!(progress.observation(), before);

        let clock = progress.clock.clone();
        env.meta.hook(Op::Get, &name, move || {
            clock.set(std::time::Duration::from_millis(33_001));
        });
        progress.set_clock_ms(3_000);
        assert_eq!(apply.step(&service, 33_001), Step::Confirmed);
        assert_eq!(
            progress.observation().unwrap().anchor,
            Some(std::time::Duration::from_millis(3_000))
        );
        let freshness = progress.freshness(progress.observation());
        assert_eq!(freshness.age_ms, Some(30_001));
        assert!(freshness.stale);
    }

    #[test]
    fn strict_poll_rechecks_retained_published_record_after_checkpoint_io() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        for material in ["missing", "unpublished", "manifest", "installation"] {
            let (env, authority, claim) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let archive = env
                .sets
                .open_archive_ha_at(authority.read().unwrap().record.head.as_ref().unwrap())
                .unwrap();
            let segment = archive
                .checkpoints()
                .last()
                .unwrap()
                .checkpoint
                .segment_sha256
                .clone();
            let name = format!("vlite/prod/sets/{}/record.json", env.set_id);
            let mut record: Record = serde_json::from_slice(&env.meta.raw(&name).unwrap()).unwrap();
            match material {
                "unpublished" => record.state = SetState::Staging,
                "manifest" => record.manifest_sha256 = "f".repeat(64),
                "installation" => record.installation_id = "other".into(),
                _ => {}
            }
            let meta = env.meta.clone();
            env.data.hook(Op::Get, &segment, move || {
                if material == "missing" {
                    meta.remove(&name);
                } else {
                    meta.set_raw(&name, &serde_json::to_vec(&record).unwrap());
                }
            });
            apply.progress().set_clock_ms(2_000);
            assert_eq!(apply.step(&service, 2_000), Step::Failed, "{material}");
            assert_eq!(apply.progress().observation(), before, "{material}");
            let owner = service.database.read().unwrap();
            assert!(
                owner.as_ref().unwrap().get(6).unwrap().is_none(),
                "{material}"
            );
        }
    }

    #[test]
    fn strict_poll_rechecks_isolated_pin_before_post_swap_confirmation() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        let (env, authority, claim) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation().unwrap();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
        let meta = env.meta.clone();
        let sets = env.sets.clone();
        let name = "vlite/prod/reader-pins/";
        env.meta.hook(Op::Get, name, move || {
            meta.hook(Op::Get, name, move || {
                sets.release_reader(&set, &pin.id).unwrap();
            });
        });
        apply.progress().set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        let observed = apply.progress().observation().unwrap();
        assert_eq!(observed.sequence, 6);
        assert_eq!(observed.anchor, before.anchor);
        let freshness = apply.progress().freshness(Some(observed));
        assert_eq!(freshness.age_ms, None);
        assert!(freshness.stale);
    }

    #[test]
    fn strict_rollover_requires_live_new_isolated_pin_after_fetch() {
        for missing in [false, true] {
            let (env, authority, claim) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            let manifest = publish_rollover(&env, &authority, &claim);
            let payload = manifest
                .manifest
                .objects
                .iter()
                .find(|entry| entry.role == cloud::ROLE_DATABASE)
                .unwrap()
                .sha256
                .clone();
            let sets = env.sets.clone();
            let selected = manifest.manifest.set_id.clone();
            env.data.hook(Op::Get, &payload, move || {
                let (_, pin) = sets
                    .reader_pins()
                    .unwrap()
                    .into_iter()
                    .find(|(set, _)| set == &selected)
                    .unwrap();
                if missing {
                    sets.release_reader(&selected, &pin.id).unwrap();
                }
            });
            apply.progress().set_clock_ms(3_000);
            assert_eq!(
                apply.step(&service, 3_000),
                if missing { Step::Retry } else { Step::Swapped }
            );
            assert!(apply.progress().failure().is_none());
            if missing {
                assert_eq!(apply.progress().observation(), before);
                assert_eq!(env.sets.reader_pins().unwrap().len(), 1);
            } else {
                let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
                assert_eq!(set, manifest.manifest.set_id);
                assert_eq!(
                    apply.progress().observation().unwrap().pinned,
                    Some(PinnedSet::new(&set, &pin.id))
                );
            }
        }
    }

    #[test]
    fn strict_enroll_authenticates_both_objects_before_pins_or_slots() {
        for field in [
            "receipt_sha256",
            "receipt_etag",
            "first_head_sha256",
            "first_head_etag",
            "startup_attempt_nonce",
            "claim_revision",
            "source_revision",
            "source_etag",
            "memory_binding_generation",
        ] {
            let (env, _, _) = setup_strict_ha();
            let mut config = strict_config(&env);
            let pin = strict_preserved(&env);
            let target = config.enrollment_target.as_mut().unwrap();
            match field {
                "receipt_sha256" => target.receipt_sha256 = "f".repeat(64),
                "receipt_etag" => target.receipt_etag = "\"other\"".into(),
                "first_head_sha256" => target.first_head_sha256 = "f".repeat(64),
                "first_head_etag" => target.first_head_etag = "\"other\"".into(),
                "startup_attempt_nonce" => target.startup_attempt_nonce = "f".repeat(32),
                "claim_revision" => target.claim_revision = "f".repeat(32),
                "source_revision" => target.source_revision = "f".repeat(32),
                "source_etag" => target.source_etag = "\"other\"".into(),
                _ => target.memory_binding_generation = 1,
            }
            assert_eq!(
                strict_attempt(&env, config).err().expect(field).code,
                "reader_apply_reseed_required"
            );
            strict_assert_preserved(&env, &pin);
        }
    }

    #[test]
    fn strict_authenticate_preserves_verifier_error_code_in_message() {
        for stale in [false, true] {
            let (env, authority, _) = setup_strict_ha();
            let config = strict_config(&env);
            let observed = env.sets.read_authority().unwrap().unwrap();
            if stale {
                env.meta.hook(Op::Get, "first-head.json", move || {
                    let current = authority.read().unwrap();
                    authority
                        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                        .unwrap();
                });
            } else {
                env.meta.set_raw(
                    &crate::server::writer_authority::image::coordination_name(
                        "vlite/prod/",
                        observed.record.epoch,
                        "claim.json",
                    ),
                    b"forged",
                );
            }
            let error = strict_attempt(&env, config).err().unwrap();
            assert_eq!(error.code, "reader_apply_reseed_required");
            assert_eq!(
                error.message,
                format!(
                    "strict enrollment receipts are unproven: {}",
                    if stale {
                        "reader_enrollment_stale"
                    } else {
                        "reader_enrollment_unproven"
                    }
                )
            );
        }
    }

    #[test]
    fn strict_reader_binding_generation_must_match_its_service() {
        let (env, _, _) = setup_strict_ha();
        let mut config = strict_config(&env);
        // Authenticate a non-empty generation, then attach the empty Service.
        use crate::server::{cloud_backup::ObjectStore, writer_fence::first_head};
        let name = first_head::first_head_name("vlite/prod/", 2);
        let blob = env.meta.get(&name, 65_536).unwrap();
        let mut first = first_head::decode_first_head(&blob.bytes).unwrap();
        first.memory_binding_generation = 1;
        env.meta.set_raw(&name, &first.encode().unwrap());
        config.enrollment_target = Some(
            super::enrollment::verify(
                &env.sets,
                "vlite/prod/",
                &std::fs::read(&config.target_file).unwrap(),
                super::enrollment::Expect {
                    lifecycle: None,
                    route_binding_generation: 1,
                },
            )
            .unwrap_or_else(|e| panic!("{}", e.message))
            .target()
            .clone(),
        );
        let apply = strict_attempt(&env, config).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert!(service.reader_failure().is_some());
        assert!(apply.progress().failure().is_some());
        // Failure remains latched across repeated attachment.
        assert!(
            reader(&slot(&env, "reader-a"))
                .with_reader_apply(&apply)
                .reader_failure()
                .is_some()
        );
    }

    #[test]
    fn strict_reenrollment_accepts_only_a_later_baseline_of_the_same_claim() {
        use crate::server::cloud_backup::ObjectStore;
        for case in [
            "same",
            "advanced",
            "writer",
            "epoch",
            "unpublished",
            "below-anchor",
            "first-sequence",
        ] {
            let (env, authority, claim) = setup_strict_ha();
            let config = strict_config(&env);
            let current = authority.read().unwrap();
            let mut manifest = env
                .sets
                .open_archive_ha_at(current.record.head.as_ref().unwrap())
                .unwrap()
                .manifest;
            let uploads: Vec<_> = manifest
                .manifest
                .objects
                .iter()
                .map(|entry| {
                    cloud::Upload::bytes(
                        if entry.role == cloud::ROLE_DATABASE {
                            cloud::ROLE_DATABASE
                        } else {
                            cloud::ROLE_BUNDLE
                        },
                        env.data
                            .raw(&format!(
                                "vlite/prod/sets/{}/objects/{}",
                                manifest.manifest.set_id, entry.sha256
                            ))
                            .unwrap(),
                    )
                })
                .collect();
            manifest.manifest.set_id = cloud::new_set_id(3_000).unwrap();
            env.sets
                .publish_ha(
                    &authority,
                    &claim,
                    &manifest,
                    &uploads,
                    3_000,
                    &cloud::fake::open,
                )
                .unwrap();
            if case == "advanced" {
                crate::server::cloud_recovery::tests::checkpoint_ha(
                    &env,
                    &authority,
                    &claim,
                    5..=8,
                );
            }
            let mut observed = authority.read().unwrap();
            let head = observed.record.head.as_mut().unwrap();
            let key = format!("vlite/prod/sets/{}/record.json", head.set_id);
            if case == "writer" || case == "epoch" {
                if case == "writer" {
                    manifest.authority.writer_id = "f".repeat(32);
                } else {
                    manifest.authority.epoch += 1;
                }
                let bytes = serde_json::to_vec(&manifest).unwrap();
                let sha = cloud::sha_hex(&bytes);
                env.data.set_raw(
                    &format!("vlite/prod/sets/{}/manifest.json", head.set_id),
                    &bytes,
                );
                head.manifest_sha256 = sha.clone();
                let mut record: Record =
                    serde_json::from_slice(&env.meta.raw(&key).unwrap()).unwrap();
                record.manifest_sha256 = sha;
                env.meta
                    .set_raw(&key, &serde_json::to_vec(&record).unwrap());
            } else if case == "unpublished" {
                let mut record: Record =
                    serde_json::from_slice(&env.meta.raw(&key).unwrap()).unwrap();
                record.state = SetState::Staging;
                env.meta
                    .set_raw(&key, &serde_json::to_vec(&record).unwrap());
            } else if case == "below-anchor" {
                head.sequence -= 1;
            }
            env.meta.set_raw(
                "vlite/prod/authority.json",
                &serde_json::to_vec(&observed.record).unwrap(),
            );
            if case == "first-sequence" {
                use crate::server::writer_fence::first_head;
                let name = first_head::first_head_name("vlite/prod/", 2);
                let mut first =
                    first_head::decode_first_head(&env.meta.raw(&name).unwrap()).unwrap();
                first.head.sequence -= 1;
                env.meta.set_raw(&name, &first.encode().unwrap());
                assert!(
                    super::enrollment::verify(
                        &env.sets,
                        "vlite/prod/",
                        &std::fs::read(&config.target_file).unwrap(),
                        Default::default(),
                    )
                    .is_err(),
                    "accepted first head whose sequence differs from the frozen base"
                );
            }
            let pin = strict_preserved(&env);
            let result = strict_attempt(&env, config);
            if case == "same" || case == "advanced" {
                let apply = result.unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
                assert_eq!(
                    apply.progress().applied().0,
                    if case == "same" { 4 } else { 8 }
                );
                apply.stop();
            } else {
                assert!(result.is_err(), "accepted {case}");
                strict_assert_preserved(&env, &pin);
            }
            // Both names remain the originals for the entire claim.
            assert!(
                env.meta
                    .get(
                        &crate::server::writer_fence::first_head::first_head_name("vlite/prod/", 2),
                        65_536
                    )
                    .is_ok()
            );
        }
    }

    #[test]
    fn strict_v1_target_is_refused_and_v2_nonce_is_32_hex() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let target = config.enrollment_target.unwrap();
        let bytes = std::fs::read(&config.target_file).unwrap();
        assert_eq!(super::EnrollmentTarget::SCHEMA, "vlite.reader-enrollment/2");
        target.validate_bytes(&bytes).unwrap();
        for nonce in [
            "b".repeat(64),
            "B".repeat(32),
            "g".repeat(32),
            "b".repeat(31),
        ] {
            let mut malformed = target.clone();
            malformed.startup_attempt_nonce = nonce;
            let error = malformed.validate_bytes(&bytes).unwrap_err();
            assert_eq!(error.code, "reader_apply_invalid");
            assert_eq!(error.message, "invalid strict enrollment target");
        }
        for nonce in ["b".repeat(32), "b".repeat(64)] {
            let mut v1 = target.clone();
            v1.schema = "vlite.reader-enrollment/1".into();
            v1.startup_attempt_nonce = nonce;
            for error in [
                v1.validate_bytes(&bytes).unwrap_err(),
                v1.validate(&config.target_file).unwrap_err(),
            ] {
                assert_eq!(error.code, "reader_apply_invalid");
                assert_eq!(error.message, "unsupported strict enrollment target");
            }
        }
    }

    #[test]
    fn strict_v2_refuses_malformed_receipt_and_first_head_fields() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let target = config.enrollment_target.unwrap();
        let bytes = std::fs::read(&config.target_file).unwrap();
        target.validate_bytes(&bytes).unwrap();
        let valid = serde_json::to_value(&target).unwrap();
        for field in ["receipt_etag", "first_head_etag", "first_head_sha256"] {
            let malformed = if field.ends_with("etag") {
                vec![
                    "".into(),
                    "e".repeat(1025),
                    "control\n".into(),
                    "\u{7f}".into(),
                ]
            } else {
                vec!["".into(), "a".repeat(63), "A".repeat(64), "g".repeat(64)]
            };
            for value in malformed {
                let mut projected = valid.clone();
                projected[field] = value.clone().into();
                let target: super::EnrollmentTarget = serde_json::from_value(projected).unwrap();
                for error in [
                    target.validate_bytes(&bytes).unwrap_err(),
                    target.validate(&config.target_file).unwrap_err(),
                ] {
                    assert_eq!(error.code, "reader_apply_invalid", "{field}: {value:?}");
                    assert_eq!(error.message, "invalid strict enrollment target");
                }
            }
        }
        let mut boundary = target;
        boundary.receipt_etag = "e".repeat(1024);
        boundary.first_head_etag = "e".repeat(1024);
        boundary.validate_bytes(&bytes).unwrap();
    }

    fn profiled_legacy_env(profile: Option<crate::server::authority::WriterProfile>) -> Env {
        use crate::server::authority::AuthorityStore;

        let mut env = setup();
        let mut manifest = env.sets.open_archive(&env.set_id).unwrap().manifest;
        let (store, prefix) = env.sets.coordination();
        let authority = AuthorityStore::new(store, prefix);
        let prepared = authority
            .create_profiled(
                &manifest.installation_id,
                "scope",
                manifest.source_lineage.as_ref().unwrap(),
                profile,
            )
            .unwrap();
        let (claim, _) = authority.claim(&prepared, 1_000).unwrap();
        let uploads: Vec<_> = manifest
            .objects
            .iter()
            .map(|entry| {
                cloud::Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    env.data
                        .raw(&format!(
                            "vlite/prod/sets/{}/objects/{}",
                            env.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        manifest.set_id = cloud::new_set_id(1_000).unwrap();
        let manifest = cloud::HaManifest {
            authority: cloud::HaIdentity {
                writer_id: claim.writer_id.clone(),
                epoch: claim.epoch,
                scope_id: prepared.record.scope_id,
                lineage: manifest.source_lineage.clone().unwrap(),
            },
            schema: "vlite.cloud-backup-ha-manifest/1".into(),
            manifest,
        };
        env.sets
            .publish_ha(
                &authority,
                &claim,
                &manifest,
                &uploads,
                1_000,
                &cloud::fake::open,
            )
            .unwrap();
        env.set_id = manifest.manifest.set_id;
        env
    }

    #[test]
    fn strict_marked_authority_refuses_a_legacy_config_before_listing_pins_or_slots() {
        use crate::server::authority::WriterProfile;

        for isolated in [false, true] {
            let env = profiled_legacy_env(Some(WriterProfile::DisposableV1));
            let mut config = config(&env);
            config.isolated_pins = isolated;
            for name in ["reader-a", "reader-b"] {
                let dir = config.follower_dir.join(name);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("sentinel"), name).unwrap();
                std::fs::write(dir.join("database.vlite"), b"old slot").unwrap();
            }
            env.meta
                .hook_nth(1, || panic!("I/O after the authority read"));
            env.data
                .hook_nth(0, || panic!("archive data I/O before refusal"));
            let error = ReaderApply::enroll_with(env.sets.clone(), config, "replica", 1_000)
                .err()
                .expect("marked authority accepted a legacy config");
            assert_eq!(error.code, "reader_enrollment_required");
            assert_eq!(error.status, StatusCode::CONFLICT);
            assert!(env.meta.disarm_nth());
            assert!(env.data.disarm_nth());
            assert!(env.sets.reader_pins().unwrap().is_empty());
            assert_eq!(env.pins(), 0);
            for name in ["reader-a", "reader-b"] {
                let dir = env.dir.path().join("followers").join(name);
                assert_eq!(
                    std::fs::read(dir.join("sentinel")).unwrap(),
                    name.as_bytes()
                );
                assert_eq!(
                    std::fs::read(dir.join("database.vlite")).unwrap(),
                    b"old slot"
                );
                assert_eq!(std::fs::read_dir(dir).unwrap().count(), 2);
            }
        }
    }

    #[test]
    fn strict_unmarked_authority_with_a_legacy_config_still_enrolls() {
        for isolated in [false, true] {
            let env = profiled_legacy_env(None);
            let mut config = config(&env);
            config.isolated_pins = isolated;
            let apply = ReaderApply::enroll_with(env.sets.clone(), config, "replica", 1_000)
                .unwrap_or_else(|error| panic!("{}: {}", error.code, error.message));
            assert_eq!(apply.progress().applied(), (4, 1_000));
            assert_eq!(env.sets.reader_pins().unwrap().len(), usize::from(isolated));
            assert_eq!(env.pins(), usize::from(!isolated));
            let database = Database::open_read_only(slot(&env, "reader-a")).unwrap();
            assert!(database.get(4).unwrap().is_some());
            database.close().unwrap();
            apply.stop();
        }
    }

    #[test]
    fn strict_projected_bytes_and_file_validation_agree() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let target = config.enrollment_target.unwrap();
        let bytes = std::fs::read(&config.target_file).unwrap();
        let valid = serde_json::to_value(&target).unwrap();
        let compare = |target: &super::EnrollmentTarget, bytes: &[u8], expected: Option<&str>| {
            std::fs::write(&config.target_file, bytes).unwrap();
            let result = |result: Result<(), super::ApiError>| {
                result.err().map(|error| (error.code, error.message))
            };
            let projected = result(target.validate_bytes(bytes));
            let file = result(target.validate(&config.target_file));
            assert_eq!(projected, file);
            assert_eq!(
                projected.as_ref().map(|(_, message)| message.as_str()),
                expected
            );
            if let Some((code, _)) = projected {
                assert_eq!(code, "reader_apply_invalid");
            }
        };
        compare(&target, &bytes, None);
        for (field, value) in [
            ("archive_target_sha256", serde_json::json!("bad")),
            ("installation_id", serde_json::json!("")),
            ("scope_id", serde_json::json!("invalid/id")),
            ("lineage", serde_json::json!("A".repeat(16))),
            ("epoch", serde_json::json!(0)),
            ("writer_id", serde_json::json!("bad")),
            ("claim_revision", serde_json::json!("bad")),
            ("startup_attempt_nonce", serde_json::json!("bad")),
            ("receipt_sha256", serde_json::json!("bad")),
            ("source_revision", serde_json::json!("bad")),
            ("source_etag", serde_json::json!("")),
            ("source_etag", serde_json::json!("e".repeat(1025))),
            ("source_etag", serde_json::json!("control\n")),
            ("baseline_set_id", serde_json::json!("bad")),
            ("baseline_manifest_sha256", serde_json::json!("bad")),
            ("memory_binding_generation", serde_json::json!(1_u64 << 53)),
        ] {
            let mut value_target = valid.clone();
            value_target[field] = value;
            compare(
                &serde_json::from_value(value_target).unwrap(),
                &bytes,
                Some("invalid strict enrollment target"),
            );
        }
        let mut unsupported = target.clone();
        unsupported.schema = "unsupported".into();
        compare(
            &unsupported,
            &bytes,
            Some("unsupported strict enrollment target"),
        );
        for (field, value) in [
            ("epoch", serde_json::json!(target.epoch + 1)),
            (
                "set_id",
                serde_json::json!(cloud::new_set_id(3_000).unwrap()),
            ),
            ("manifest_sha256", serde_json::json!("f".repeat(64))),
            ("chain_sha256", serde_json::json!("bad")),
            ("index_sha256", serde_json::json!("bad")),
        ] {
            let mut value_target = valid.clone();
            value_target["selected_head"][field] = value;
            compare(
                &serde_json::from_value(value_target).unwrap(),
                &bytes,
                Some("invalid strict enrollment target"),
            );
        }
        let mut changed = bytes.clone();
        changed.push(b' ');
        compare(
            &target,
            &changed,
            Some("strict archive target digest differs"),
        );
        for (bytes, expected) in [
            (b"not json".to_vec(), "invalid strict archive target"),
            (b"{}".to_vec(), "invalid strict archive target"),
            (
                br#"{"account":"archive","container":"data","prefix":"../"}"#.to_vec(),
                "invalid strict archive target",
            ),
            (vec![b' '; 65_537], "strict archive target digest differs"),
        ] {
            let mut target = target.clone();
            target.archive_target_sha256 = cloud::sha_hex(&bytes);
            compare(&target, &bytes, Some(expected));
        }
        let mut boundary = bytes.clone();
        boundary.resize(65_536, b' ');
        let mut bounded = target.clone();
        bounded.archive_target_sha256 = cloud::sha_hex(&boundary);
        compare(&bounded, &boundary, None);
        let mut mismatch = target.clone();
        mismatch.authority_prefix = "another/".into();
        compare(&mismatch, &bytes, Some("strict authority locator differs"));
        std::fs::remove_file(&config.target_file).unwrap();
        assert_eq!(
            target.validate(&config.target_file).unwrap_err().message,
            "cannot read strict archive target"
        );
        let mut invalid = target;
        invalid.epoch = 0;
        assert_eq!(
            invalid.validate(&config.target_file).unwrap_err().message,
            "invalid strict enrollment target",
            "identity validation must still precede file access"
        );
    }

    fn strict_successor(
        env: &Env,
        authority: &crate::server::authority::AuthorityStore,
    ) -> crate::server::authority::Claim {
        let current = authority.read().unwrap();
        let old = env
            .sets
            .open_archive_ha_at(
                current
                    .record
                    .head
                    .as_ref()
                    .or(current.record.base.as_ref())
                    .unwrap(),
            )
            .unwrap();
        let prepared = if current.record.phase == crate::server::authority::Phase::Recovering {
            current
        } else {
            authority
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap()
        };
        let (claim, _) = if let Some(maintenance) = &prepared.record.maintenance {
            authority
                .claim_maintenance(&prepared, &maintenance.operation_id, 2_000)
                .unwrap()
        } else {
            authority.claim(&prepared, 2_000).unwrap()
        };
        let mut manifest = old.manifest;
        let mut uploads: Vec<_> = manifest
            .manifest
            .objects
            .iter()
            .map(|entry| {
                cloud::Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    env.data
                        .raw(&format!(
                            "vlite/prod/sets/{}/objects/{}",
                            manifest.manifest.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        let snapshot_sequence = prepared.record.base.as_ref().unwrap().sequence;
        if snapshot_sequence > manifest.manifest.database.commits {
            let source = env.dir.path().join("source.vlite");
            let mut database = Database::open(&source).unwrap();
            puts(5..=8)(&mut database);
            database.close().unwrap();
            let snapshot = cloud::Upload::file(cloud::ROLE_DATABASE, source.clone()).unwrap();
            let mut bundle: serde_json::Value = serde_json::from_slice(
                &env.data
                    .raw(&format!(
                        "vlite/prod/sets/{}/objects/{}",
                        manifest.manifest.set_id,
                        manifest
                            .manifest
                            .objects
                            .iter()
                            .find(|entry| entry.role == cloud::ROLE_BUNDLE)
                            .unwrap()
                            .sha256
                    ))
                    .unwrap(),
            )
            .unwrap();
            bundle["database_sha256"] = serde_json::json!(snapshot.sha256);
            uploads = vec![
                snapshot,
                cloud::Upload::bytes(cloud::ROLE_BUNDLE, serde_json::to_vec(&bundle).unwrap()),
            ];
            manifest.manifest = cloud::Manifest::new(
                &cloud::new_set_id(2_000).unwrap(),
                &manifest.manifest.installation_id,
                2_000,
                &crate::maintenance::verify(&source).unwrap(),
                &crate::maintenance::inspect_detail(&source).unwrap(),
                &uploads,
                cloud::fake::policy_capture(),
            );
        } else {
            manifest.manifest.set_id = cloud::new_set_id(2_000).unwrap();
        }
        manifest.authority.writer_id = claim.writer_id.clone();
        manifest.authority.epoch = claim.epoch;
        env.sets
            .publish_ha(
                authority,
                &claim,
                &manifest,
                &uploads,
                2_000,
                &cloud::fake::open,
            )
            .unwrap();
        if snapshot_sequence == 4 {
            crate::server::cloud_recovery::tests::checkpoint_ha(env, authority, &claim, 5..=8);
        }
        claim
    }

    #[test]
    fn strict_enroll_missing_authority_never_uses_published_legacy() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        env.meta.remove("vlite/prod/authority.json");
        assert!(
            strict_attempt(&env, config).is_err(),
            "strict enrollment accepted missing authority"
        );
    }

    #[test]
    fn strict_enroll_base_is_never_an_initial_confirmation() {
        let (env, authority, _) = setup_strict_ha();
        let config = strict_config(&env);
        let current = authority.read().unwrap();
        authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        assert!(
            strict_attempt(&env, config).is_err(),
            "strict enrollment confirmed a recovering base"
        );
    }

    fn strict_preserved(env: &Env) -> String {
        for name in ["reader-a", "reader-b"] {
            let path = slot(env, name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"old verified slot").unwrap();
        }
        env.sets
            .pin_reader(&env.set_id, &super::pin_reason("strict-replica"), 1)
            .unwrap()
            .id
    }

    fn strict_assert_preserved(env: &Env, pin: &str) {
        for name in ["reader-a", "reader-b"] {
            assert_eq!(
                std::fs::read(slot(env, name)).unwrap(),
                b"old verified slot"
            );
        }
        let pins = env.sets.reader_pins().unwrap();
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].1.id, pin);
    }

    #[test]
    fn strict_missing_authority_preserves_pins_with_explicit_legacy_candidate() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let legacy = env
            .sets
            .list()
            .unwrap()
            .sets
            .into_iter()
            .filter_map(|set| set.record)
            .find(|record| {
                record.state == SetState::Published
                    && env
                        .data
                        .raw(&format!("vlite/prod/sets/{}/manifest.json", record.set_id))
                        .is_some_and(|bytes| {
                            serde_json::from_slice::<serde_json::Value>(&bytes)
                                .unwrap()
                                .get("authority")
                                .is_none()
                        })
            })
            .expect("setup_ha retains the separately published legacy envelope");
        let manifest = env
            .data
            .raw(&format!("vlite/prod/sets/{}/manifest.json", legacy.set_id))
            .unwrap();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
        assert!(manifest.get("authority").is_none());
        let pin = strict_preserved(&env);
        env.meta.remove("vlite/prod/authority.json");
        env.meta.fault(Op::List, "sets/", Fault::Refuse, 0, 100);
        assert_eq!(
            strict_attempt(&env, config).err().unwrap().code,
            "reader_apply_reseed_required"
        );
        strict_assert_preserved(&env, &pin);
    }

    #[test]
    fn strict_recovering_restarts_never_refresh_or_replace_slots() {
        let (env, authority, _) = setup_strict_ha();
        let current = authority.read().unwrap();
        let config = strict_config(&env);
        let pin = strict_preserved(&env);
        authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        for now in [1_000, 31_001, 90_000] {
            let error = ReaderApply::enroll_clocked(
                env.sets.clone(),
                strict_config_from(&config),
                "strict-replica",
                now,
                Progress::manual_clock(now),
            )
            .err()
            .expect("Recovering must refuse enrollment at every restart time");
            assert_eq!(error.code, "reader_apply_reseed_required");
            strict_assert_preserved(&env, &pin);
        }
    }

    fn strict_config_from(config: &ReaderApplyConfig) -> ReaderApplyConfig {
        ReaderApplyConfig {
            target_file: config.target_file.clone(),
            shared_key_file: config.shared_key_file.clone(),
            follower_dir: config.follower_dir.clone(),
            capacity_bytes: config.capacity_bytes,
            staleness_bound_ms: config.staleness_bound_ms,
            poll_interval_ms: config.poll_interval_ms,
            isolated_pins: config.isolated_pins,
            enrollment_target: config.enrollment_target.clone(),
            encryption_key: config.encryption_key.clone(),
        }
    }

    #[test]
    fn strict_serving_rejects_sequence_below_receipt() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let target: super::EnrollmentTarget = serde_json::from_value(
            serde_json::to_value(config.enrollment_target.unwrap()).unwrap(),
        )
        .unwrap();
        let mut observed = env.sets.read_authority().unwrap().unwrap();
        let sequence = target.selected_head.sequence;
        observed.record.head.as_mut().unwrap().sequence = sequence.checked_sub(1).unwrap();
        let error = target.serving(Some(&observed)).unwrap_err();
        assert_eq!(error.code, "reader_apply_reseed_required");
        for sequence in [sequence, sequence + 1] {
            observed.record.head.as_mut().unwrap().sequence = sequence;
            assert!(
                target.serving(Some(&observed)).is_ok(),
                "serving guard refused equal or greater sequence {sequence}"
            );
        }
    }

    #[test]
    fn strict_enroll_refuses_non_published_head_record_without_applying() {
        for state in [SetState::DeletePending, SetState::Staging] {
            let (env, _, _) = setup_strict_ha();
            let config = strict_config(&env);
            let pin = env
                .sets
                .pin_reader(&env.set_id, &super::pin_reason("strict-replica"), 1)
                .unwrap();
            let mut record = record(&env);
            record.state = state;
            let meta = env.meta.clone();
            // Read authority and the three archive records before changing only
            // state for resolve's final record read, not an earlier archive check.
            env.meta.hook_nth(4, move || {
                meta.set_raw(
                    &format!("vlite/prod/sets/{}/record.json", record.set_id),
                    &serde_json::to_vec(&record).unwrap(),
                );
            });
            for name in ["reader-a", "reader-b"] {
                let sentinel = slot(&env, name);
                std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
                std::fs::write(&sentinel, b"preserve until validated").unwrap();
            }
            let error = strict_attempt(&env, config).err().unwrap();
            assert_eq!(error.code, "reader_apply_reseed_required", "{state:?}");
            assert_eq!(
                error.message,
                "strict enrollment receipts are unproven: reader_enrollment_unproven",
                "{state:?}"
            );
            for name in ["reader-a", "reader-b"] {
                assert_eq!(
                    std::fs::read(slot(&env, name)).unwrap(),
                    b"preserve until validated",
                    "{state:?} enrollment changed a follower slot"
                );
            }
            let pins = env.sets.reader_pins().unwrap();
            assert_eq!(pins.len(), 1);
            assert_eq!(pins[0].1.id, pin.id);
        }
    }

    #[test]
    fn strict_enroll_rejects_receipt_identity_substitution() {
        for field in ["installation_id", "scope_id", "lineage", "writer_id"] {
            let (env, authority, _) = setup_strict_ha();
            let config = strict_config(&env);
            let mut current = serde_json::to_value(authority.read().unwrap().record).unwrap();
            current[field] = serde_json::json!(match field {
                "lineage" => "f".repeat(16),
                "writer_id" => "f".repeat(32),
                _ => "substituted".into(),
            });
            env.meta.set_raw(
                "vlite/prod/authority.json",
                &serde_json::to_vec(&current).unwrap(),
            );
            assert!(
                strict_attempt(&env, config).is_err(),
                "strict enrollment accepted a substituted {field}"
            );
        }
        for field in ["archive_target_sha256", "chain_sha256"] {
            let (env, _, _) = setup_strict_ha();
            let mut config = strict_config(&env);
            let target = config.enrollment_target.as_mut().unwrap();
            if field == "chain_sha256" {
                target.selected_head.chain_sha256 = "f".repeat(64);
            } else {
                target.archive_target_sha256 = "f".repeat(64);
            }
            assert!(
                strict_attempt(&env, config).is_err(),
                "strict enrollment accepted substituted {field}"
            );
        }
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        let valid = serde_json::to_value(config.enrollment_target.unwrap()).unwrap();
        let sentinel = slot(&env, "reader-a");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, b"old verified slot").unwrap();
        let pin = env
            .sets
            .pin_reader(&env.set_id, &super::pin_reason("strict-replica"), 1)
            .unwrap();
        for (field, value) in [
            ("schema", serde_json::json!("vlite.reader-enrollment/1")),
            ("epoch", serde_json::json!(0)),
            ("startup_attempt_nonce", serde_json::json!("not-a-nonce")),
            ("receipt_sha256", serde_json::json!("not-a-digest")),
            ("claim_revision", serde_json::json!("not-a-revision")),
            ("memory_binding_generation", serde_json::json!(1_u64 << 53)),
        ] {
            let mut projected = valid.clone();
            projected[field] = value;
            let mut config = strict_config(&env);
            config.enrollment_target = Some(serde_json::from_value(projected).unwrap());
            assert!(
                strict_attempt(&env, config).is_err(),
                "invalid strict field accepted: {field}"
            );
            assert_eq!(std::fs::read(&sentinel).unwrap(), b"old verified slot");
            assert!(
                env.sets
                    .reader_pins()
                    .unwrap()
                    .iter()
                    .any(|(_, existing)| existing.id == pin.id)
            );
        }
        let mut unknown = valid.clone();
        unknown["unknown"] = serde_json::json!(true);
        assert!(serde_json::from_value::<super::EnrollmentTarget>(unknown).is_err());
        let mut unknown_head = valid.clone();
        unknown_head["selected_head"]["unknown"] = serde_json::json!(true);
        assert!(serde_json::from_value::<super::EnrollmentTarget>(unknown_head).is_err());
        for field in valid.as_object().unwrap().keys() {
            let mut missing = valid.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<super::EnrollmentTarget>(missing).is_err(),
                "strict target accepted missing {field}"
            );
        }
    }

    #[test]
    fn strict_enroll_ignores_newest_published_orphan() {
        let (env, _, _) = setup_strict_ha();
        let config = strict_config(&env);
        extra_set(&env, true, SetState::Published);
        env.meta.fault(Op::List, "sets/", Fault::Refuse, 0, 100);
        let result = strict_attempt(&env, config);
        assert!(
            result.is_ok(),
            "strict enrollment consulted listing instead of exact head"
        );
        assert_eq!(result.unwrap().progress().applied().0, 4);
    }

    #[test]
    fn strict_enroll_refuses_previous_epoch_and_corrupt_head_material() {
        use super::enrollment::tests::setup_strict_ha as setup_ha;
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        for corrupt in [false, true] {
            let (env, authority, claim) = setup_ha();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let config = strict_config(&env);
            let current = authority.read().unwrap();
            if corrupt {
                let head = current.record.head.unwrap();
                env.data.set_raw(
                    &format!(
                        "vlite/prod/sets/{}/objects/{}",
                        head.set_id,
                        head.index_sha256.unwrap()
                    ),
                    b"corrupt",
                );
            } else {
                let mut record = current.record;
                record.epoch += 1;
                record.head.as_mut().unwrap().epoch += 1;
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&record).unwrap(),
                );
            }
            let sentinel = slot(&env, "reader-a");
            std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
            std::fs::write(&sentinel, b"preserve until validated").unwrap();
            assert!(strict_attempt(&env, config).is_err());
            assert_eq!(
                std::fs::read(&sentinel).ok().as_deref(),
                Some(b"preserve until validated".as_slice()),
                "invalid strict head destroyed old slots"
            );
        }
    }

    #[test]
    fn strict_corrupt_manifest_database_and_legacy_head_never_enroll() {
        for material in ["manifest", "database", "legacy"] {
            let (env, _, _) = setup_strict_ha();
            let mut config = strict_config(&env);
            let pin = strict_preserved(&env);
            let head = env
                .sets
                .read_authority()
                .unwrap()
                .unwrap()
                .record
                .head
                .unwrap();
            let manifest_key = format!("vlite/prod/sets/{}/manifest.json", head.set_id);
            let archive = env.sets.open_archive_ha_at(&head).unwrap();
            match material {
                "manifest" => env.data.set_raw(&manifest_key, b"corrupt"),
                "database" => {
                    let database = archive
                        .manifest
                        .manifest
                        .objects
                        .iter()
                        .find(|object| object.role == cloud::ROLE_DATABASE)
                        .unwrap();
                    env.data.set_raw(
                        &format!(
                            "vlite/prod/sets/{}/objects/{}",
                            head.set_id, database.sha256
                        ),
                        b"corrupt",
                    );
                }
                "legacy" => {
                    let bytes = serde_json::to_vec(&archive.manifest.manifest).unwrap();
                    let sha = cloud::sha_hex(&bytes);
                    let mut record = record(&env);
                    record.manifest_sha256.clone_from(&sha);
                    env.meta.set_raw(
                        &format!("vlite/prod/sets/{}/record.json", head.set_id),
                        &serde_json::to_vec(&record).unwrap(),
                    );
                    let mut observed = env.sets.read_authority().unwrap().unwrap();
                    observed
                        .record
                        .head
                        .as_mut()
                        .unwrap()
                        .manifest_sha256
                        .clone_from(&sha);
                    env.meta.set_raw(
                        "vlite/prod/authority.json",
                        &serde_json::to_vec(&observed.record).unwrap(),
                    );
                    let target = config.enrollment_target.as_mut().unwrap();
                    target.baseline_manifest_sha256.clone_from(&sha);
                    target.selected_head.manifest_sha256 = sha;
                    env.data.set_raw(&manifest_key, &bytes);
                }
                _ => unreachable!(),
            }
            assert!(strict_attempt(&env, config).is_err(), "accepted {material}");
            if material == "database" {
                for name in ["reader-a", "reader-b"] {
                    assert!(!slot(&env, name).exists(), "corrupt fetched bytes survived");
                }
            } else {
                strict_assert_preserved(&env, &pin);
            }
        }
    }

    #[test]
    fn strict_fetch_rechecks_missing_authority_and_two_claim_advances() {
        for missing in [true, false] {
            let (env, authority, _) = setup_strict_ha();
            let config = strict_config(&env);
            let archive = env
                .sets
                .open_archive_ha_at(authority.read().unwrap().record.head.as_ref().unwrap())
                .unwrap();
            let payload = archive
                .manifest
                .manifest
                .objects
                .iter()
                .find(|entry| entry.role == cloud::ROLE_DATABASE)
                .unwrap()
                .sha256
                .clone();
            let meta = env.meta.clone();
            env.data.hook(Op::Get, &payload, move || {
                if missing {
                    meta.remove("vlite/prod/authority.json");
                } else {
                    for _ in 0..2 {
                        let current = authority.read().unwrap();
                        let prepared = authority
                            .prepare_transfer(
                                &current,
                                current.record.epoch,
                                &current.record.revision,
                            )
                            .unwrap();
                        authority.claim(&prepared, 2_000).unwrap();
                    }
                }
            });
            let error = strict_attempt(&env, config)
                .err()
                .expect("enrollment stamped bytes after authority disappeared or advanced twice");
            assert_eq!(error.code, "reader_apply_reseed_required");
            for name in ["reader-a", "reader-b"] {
                assert!(!slot(&env, name).exists(), "unconfirmed slot survived");
            }
        }
    }

    #[test]
    fn strict_follow_rechecks_missing_authority_and_two_claim_advances() {
        use super::enrollment::tests::setup_strict_ha as setup_ha;
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        for missing in [true, false] {
            let (env, authority, claim) = setup_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let archive = env
                .sets
                .open_archive_ha_at(authority.read().unwrap().record.head.as_ref().unwrap())
                .unwrap();
            let segment = archive
                .checkpoints()
                .last()
                .unwrap()
                .checkpoint
                .segment_sha256
                .clone();
            let meta = env.meta.clone();
            env.data.hook(Op::Get, &segment, move || {
                if missing {
                    meta.remove("vlite/prod/authority.json");
                } else {
                    for _ in 0..2 {
                        let current = authority.read().unwrap();
                        let prepared = authority
                            .prepare_transfer(
                                &current,
                                current.record.epoch,
                                &current.record.revision,
                            )
                            .unwrap();
                        authority.claim(&prepared, 2_000).unwrap();
                    }
                }
            });
            apply.progress().set_clock_ms(2_000);
            assert_eq!(apply.step(&service, 2_000), Step::Failed);
            assert_eq!(apply.progress().observation(), before);
            let owner = service.database.read().unwrap();
            assert!(owner.as_ref().unwrap().get(6).unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn strict_follow_retries_concurrent_checkpoints_without_refreshing_a_stale_position() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        for (after_swap, rollback) in [(false, false), (true, false), (false, true)] {
            let (env, authority, claim) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let progress = apply.progress();
            let before = progress.observation().unwrap();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let name = "vlite/prod/authority.json";
            let selected = env.meta.raw(name).unwrap();
            checkpoint_ha(&env, &authority, &claim, 7..=8);
            let advanced = env.meta.raw(name).unwrap();
            env.meta.set_raw(name, &selected);
            // Publish the next checkpoint at the pre- or post-swap authority read.
            let meta = env.meta.clone();
            env.meta.hook(Op::Get, name, move || {
                let store = meta.clone();
                let publish = move || store.set_raw(name, &advanced);
                if after_swap {
                    let later = meta.clone();
                    meta.hook(Op::Get, name, move || later.hook(Op::Get, name, publish));
                } else {
                    meta.hook(Op::Get, name, publish);
                }
            });
            progress.set_clock_ms(2_000);
            assert_eq!(
                apply.step(&service, 2_000),
                Step::Retry,
                "{:?}",
                progress.failure()
            );
            let pending = progress.observation().unwrap();
            assert_eq!(pending.pinned, before.pinned);
            assert_eq!(pending.anchor, before.anchor);
            if after_swap {
                assert_eq!(pending.sequence, 6);
                assert_eq!(
                    status(&service, "/ready").await,
                    StatusCode::SERVICE_UNAVAILABLE
                );
            } else {
                assert_eq!(pending, before);
            }
            progress.set_clock_ms(3_000);
            if rollback {
                env.meta.set_raw(name, &selected);
                assert_eq!(apply.step(&service, 3_000), Step::Failed);
                assert_eq!(progress.observation(), Some(before));
                continue;
            }
            assert_eq!(apply.step(&service, 3_000), Step::Swapped);
            assert_eq!(progress.applied(), (8, 3_000));
            assert_eq!(status(&service, "/v1/vectors/8").await, StatusCode::OK);
        }
    }

    #[tokio::test]
    async fn strict_advance_is_unconfirmed_until_the_post_swap_authority_check() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;

        let (env, authority, claim) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let progress = apply.progress();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        progress.set_clock_ms(2_000);

        // Fail only the post-swap recheck, after selection and the pre-swap check.
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, 2, 1);
        assert_eq!(apply.step(&service, 2_000), Step::Retry);
        {
            let db = service.database.read().unwrap();
            assert!(db.as_ref().unwrap().get(6).unwrap().is_some());
        }
        let pending = progress.freshness(progress.observation());
        assert_eq!((pending.sequence, pending.epoch), (6, Some(claim.epoch)));
        assert!(pending.stale);
        assert_eq!(pending.age_ms, None);
        for uri in ["/ready", "/v1/vectors/6"] {
            assert_eq!(status(&service, uri).await, StatusCode::SERVICE_UNAVAILABLE);
        }

        progress.set_clock_ms(3_000);
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        assert_eq!(progress.applied(), (6, 3_000));
        for uri in ["/ready", "/v1/vectors/6"] {
            assert_eq!(status(&service, uri).await, StatusCode::OK);
        }
    }

    #[test]
    fn strict_recovering_then_published_successor_requires_replacement() {
        let (env, authority, _) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        let current = authority.read().unwrap();
        authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        for now in [20_000, 31_001] {
            apply.progress().set_clock_ms(now);
            assert_eq!(apply.step(&service, now), Step::Retry);
            assert_eq!(apply.progress().observation(), before);
        }
        assert!(service.reader_stale(31_001));
        strict_successor(&env, &authority);
        assert_eq!(apply.step(&service, 32_000), Step::Retry);
        assert!(apply.progress().failure().is_none());
        assert_eq!(apply.progress().observation(), before);
        let owner = service.database.read().unwrap();
        assert!(owner.as_ref().unwrap().get(8).unwrap().is_none());
    }

    #[test]
    fn strict_enroll_transfer_during_fetch_never_stamps_successor() {
        use super::enrollment::tests::setup_strict_ha as setup_ha;
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        let (env, authority, _) = setup_ha();
        let config = strict_config(&env);
        let current = authority.read().unwrap();
        let archive = env
            .sets
            .open_archive_ha_at(current.record.head.as_ref().unwrap())
            .unwrap();
        let payload = archive
            .manifest
            .manifest
            .objects
            .iter()
            .find(|entry| entry.role == cloud::ROLE_DATABASE)
            .unwrap()
            .sha256
            .clone();
        env.data.hook(Op::Get, &payload, move || {
            authority
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
        });
        assert!(
            strict_attempt(&env, config).is_err(),
            "strict enrollment published after transfer during fetch"
        );

        let (env, authority, claim) = setup_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let current = authority.read().unwrap();
        let archive = env
            .sets
            .open_archive_ha_at(current.record.head.as_ref().unwrap())
            .unwrap();
        let segment = archive
            .checkpoints()
            .last()
            .unwrap()
            .checkpoint
            .segment_sha256
            .clone();
        env.data.hook(Op::Get, &segment, move || {
            authority
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
        });
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(
            apply.progress().observation(),
            before,
            "follow race refreshed the old observation"
        );
        let database = Database::open_read_only(slot(&env, "reader-a")).unwrap();
        assert!(
            database.get(6).unwrap().is_none(),
            "follow race exposed unconfirmed bytes"
        );
        database.close().unwrap();

        let (env, authority, _) = setup_ha();
        let config = strict_config(&env);
        let current = authority.read().unwrap();
        let archive = env
            .sets
            .open_archive_ha_at(current.record.head.as_ref().unwrap())
            .unwrap();
        let payload = archive
            .manifest
            .manifest
            .objects
            .iter()
            .find(|entry| entry.role == cloud::ROLE_DATABASE)
            .unwrap()
            .sha256
            .clone();
        env.data.hook(Op::Get, &payload, move || {
            authority.barrier().unwrap();
        });
        assert!(
            strict_attempt(&env, config).is_ok(),
            "barrier-only ETag movement rejected valid bytes"
        );
    }

    #[test]
    fn strict_enroll_allows_verified_same_baseline_progress_not_reset() {
        use super::enrollment::tests::setup_strict_ha as setup_ha;
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let config = strict_config(&env);
        let receipt = config.enrollment_target.clone();
        checkpoint_ha(&env, &authority, &claim, 7..=8);
        let clock = Progress::manual_clock(1_000);
        let slow = clock.clone();
        env.data.hook(Op::Get, "", move || {
            slow.set(std::time::Duration::from_millis(32_000))
        });
        let result =
            ReaderApply::enroll_clocked(env.sets.clone(), config, "strict-replica", 1_000, clock);
        assert!(
            result.is_err(),
            "strict enrollment reported success after consuming freshness bound"
        );
        let mut current_config = strict_config(&env);
        current_config.enrollment_target = receipt;
        let apply = strict_attempt(&env, current_config).unwrap();
        assert_eq!(apply.progress().applied().0, 8);
        assert_eq!(
            apply.progress().observation().unwrap().anchor,
            Some(std::time::Duration::from_millis(1_000))
        );
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint_ha(&env, &authority, &claim, 9..=10);
        let clock = apply.progress().clock.clone();
        env.data.hook(Op::Get, "", move || {
            clock.set(std::time::Duration::from_millis(5_000))
        });
        apply.progress().set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 5_000), Step::Swapped);
        assert_eq!(
            apply.progress().observation().unwrap().anchor,
            Some(std::time::Duration::from_millis(2_000))
        );
        assert_eq!(apply.progress().applied().0, 10);
    }

    #[test]
    fn strict_follow_recovering_keeps_old_anchor_then_requires_new_head_reseed() {
        let (env, authority, _) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        let current = authority.read().unwrap();
        authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        apply.progress().set_clock_ms(20_000);
        assert_eq!(
            apply.step(&service, 20_000),
            Step::Retry,
            "Recovering is not a confirmation"
        );
        assert_eq!(apply.progress().observation(), before);
        let mut successor = current.record;
        successor.epoch += 1;
        successor.head.as_mut().unwrap().epoch += 1;
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&successor).unwrap(),
        );
        assert_eq!(apply.step(&service, 21_000), Step::Failed);
        assert_eq!(apply.progress().observation(), before);
    }

    #[test]
    fn strict_replacement_serves_new_head_data_not_predecessor_slots() {
        let (env, authority, _) = setup_strict_ha();
        let old_config = strict_config(&env);
        let old = strict_attempt(&env, strict_config(&env)).unwrap();
        old.stop();
        let previous = std::fs::read(slot(&env, "reader-a")).unwrap();
        strict_successor(&env, &authority);
        assert!(
            strict_attempt(&env, old_config).is_err(),
            "replacement recycled predecessor enrollment target"
        );
        assert_eq!(std::fs::read(slot(&env, "reader-a")).unwrap(), previous);
        let replacement = strict_attempt(&env, strict_config(&env)).unwrap();
        assert_eq!(replacement.progress().applied().0, 8);
        assert_eq!(
            replacement.progress().epoch(),
            Some(authority.read().unwrap().record.epoch)
        );
        for name in ["reader-a", "reader-b"] {
            let database = Database::open_read_only(slot(&env, name)).unwrap();
            assert_eq!(database.get(8).unwrap().unwrap().payload, b"p8");
            database.close().unwrap();
        }
    }

    #[tokio::test]
    async fn strict_same_sequence_replacement_keeps_inflight_predecessor_stamp() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        use axum::routing::get;
        let (env, authority, claim) = setup_strict_ha();
        checkpoint_ha(&env, &authority, &claim, 9..=12);
        let mut old_config = strict_config(&env);
        old_config.follower_dir = env.dir.path().join("retired-followers");
        let old_path = old_config
            .follower_dir
            .join("reader-a")
            .join("database.vlite");
        let stale_config = strict_config_from(&old_config);
        let old = strict_attempt(&env, old_config).unwrap();
        let old_epoch = old.progress().epoch().unwrap();
        let service = reader(&old_path).with_reader_apply(&old);
        let entered = Arc::new(tokio::sync::Notify::new());
        let resume = Arc::new(tokio::sync::Notify::new());
        let handler_service = service.clone();
        let handler_entered = entered.clone();
        let handler_resume = resume.clone();
        let app = axum::Router::new()
            .route(
                "/probe",
                get(move || {
                    let service = handler_service.clone();
                    let entered = handler_entered.clone();
                    let resume = handler_resume.clone();
                    async move {
                        let payload = service
                            .database
                            .read()
                            .unwrap()
                            .as_ref()
                            .unwrap()
                            .get(12)
                            .unwrap()
                            .unwrap()
                            .payload
                            .clone();
                        entered.notify_one();
                        resume.notified().await;
                        payload
                    }
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                service,
                crate::server::observe,
            ));
        let pending = tokio::spawn(
            app.oneshot(
                Request::builder()
                    .uri("/probe")
                    .body(Body::empty())
                    .unwrap(),
            ),
        );
        tokio::time::timeout(std::time::Duration::from_secs(10), entered.notified())
            .await
            .expect("predecessor request did not reach its response barrier");
        // A successor starts from the same baseline but commits different IDs:
        // both positions are sequence 8, not the same content or claim.
        let archive = env
            .sets
            .open_archive_ha_at(authority.read().unwrap().record.head.as_ref().unwrap())
            .unwrap();
        let database = archive
            .manifest
            .manifest
            .objects
            .iter()
            .find(|entry| entry.role == cloud::ROLE_DATABASE)
            .unwrap();
        std::fs::write(
            env.dir.path().join("source.vlite"),
            env.data
                .raw(&format!(
                    "vlite/prod/sets/{}/objects/{}",
                    archive.manifest.manifest.set_id, database.sha256
                ))
                .unwrap(),
        )
        .unwrap();
        strict_successor(&env, &authority);
        assert_eq!(
            strict_attempt(&env, stale_config).err().unwrap().code,
            "reader_apply_reseed_required",
            "equal sequence must not authorize the predecessor claim",
        );
        let replacement = strict_attempt(&env, strict_config(&env)).unwrap();
        assert_eq!(old.progress().applied().0, 8);
        assert_eq!(replacement.progress().applied().0, 8);
        let new_epoch = replacement.progress().epoch().unwrap();
        assert!(new_epoch > old_epoch);
        for name in ["reader-a", "reader-b"] {
            let database = Database::open_read_only(slot(&env, name)).unwrap();
            assert_eq!(database.get(8).unwrap().unwrap().payload, b"p8");
            assert!(database.get(12).unwrap().is_none());
            database.close().unwrap();
        }
        resume.notify_one();
        let response = pending.await.unwrap().unwrap();
        assert_eq!(response.headers()["x-vlite-applied-sequence"], "8");
        assert_eq!(response.headers()["x-vlite-epoch"], old_epoch.to_string());
        assert_eq!(
            axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap()
                .as_ref(),
            b"p12",
        );
        assert_eq!(old.progress().epoch(), Some(old_epoch));
        assert_eq!(replacement.progress().epoch(), Some(new_epoch));
    }

    fn slot(env: &Env, name: &str) -> std::path::PathBuf {
        config(env).follower_dir.join(name).join("database.vlite")
    }

    fn record(env: &Env) -> Record {
        env.sets
            .list()
            .unwrap()
            .sets
            .into_iter()
            .find(|set| set.set_id == env.set_id)
            .unwrap()
            .record
            .unwrap()
    }

    fn extra_set(env: &Env, newer: bool, state: SetState) -> String {
        let mut record = record(env);
        record.created_unix_ms = if newer {
            record.created_unix_ms + 10_000
        } else {
            record.created_unix_ms - 10_000
        };
        record.set_id = cloud::new_set_id(record.created_unix_ms).unwrap();
        record.state = state;
        record.pins.clear();
        env.meta.set_raw(
            &format!("vlite/prod/sets/{}/record.json", record.set_id),
            &serde_json::to_vec(&record).unwrap(),
        );
        record.set_id
    }

    #[test]
    fn reader_apply_config_validation() {
        use serde_json::json;
        let dir = tempfile::tempdir().unwrap();
        let follower = dir.path().join("followers");
        let served = follower.join("reader-a").join("database.vlite");
        let file = dir.path().join("reader.json");
        let valid = json!({
            "target_file":"never-read-secret",
            "follower_dir":follower,
            "capacity_bytes":1073741824u64,
            "staleness_bound_ms":3600000,
            "poll_interval_ms":1
        });
        std::fs::write(&file, valid.to_string()).unwrap();
        ReaderApplyConfig::load(&file, &served).unwrap();
        let mut isolated = valid.clone();
        isolated["isolated_pins"] = json!(true);
        std::fs::write(&file, isolated.to_string()).unwrap();
        assert!(
            ReaderApplyConfig::load(&file, &served)
                .unwrap()
                .isolated_pins
        );
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove("poll_interval_ms");
        let mut cases = vec![missing];
        for (key, value) in [
            ("unknown", json!("never-echo")),
            ("isolated_pins", json!("never-echo")),
            ("capacity_bytes", json!(0)),
            ("capacity_bytes", json!(1073741825u64)),
            ("staleness_bound_ms", json!(0)),
            ("staleness_bound_ms", json!(3600001)),
            ("poll_interval_ms", json!(0)),
            ("poll_interval_ms", json!(3600000)),
            ("follower_dir", json!("relative")),
            ("follower_dir", json!(follower.join("..").join("other"))),
            (
                "follower_dir",
                json!(format!(
                    "{}{s}.{s}other",
                    follower.display(),
                    s = std::path::MAIN_SEPARATOR
                )),
            ),
        ] {
            let mut value_config = valid.clone();
            value_config[key] = value;
            cases.push(value_config);
        }
        for value in cases {
            std::fs::write(&file, value.to_string()).unwrap();
            let error = ReaderApplyConfig::load(&file, &served).unwrap_err();
            assert!(error.starts_with("reader_apply_invalid:"), "{error}");
            assert!(!error.contains("never-"), "{error}");
        }
        std::fs::write(&file, valid.to_string()).unwrap();
        assert!(ReaderApplyConfig::load(&file, &dir.path().join("wrong")).is_err());
        std::fs::write(&file, vec![b' '; 65_537]).unwrap();
        assert!(
            ReaderApplyConfig::load(&file, &served)
                .unwrap_err()
                .contains("64 KiB")
        );
    }

    #[test]
    fn reader_apply_enroll_pins_newest_published_set() {
        let env = setup();
        extra_set(&env, false, SetState::Published);
        extra_set(&env, true, SetState::Staging);
        let untouched = config(&env).follower_dir.join("unrelated");
        std::fs::create_dir_all(&untouched).unwrap();
        std::fs::write(untouched.join("keep"), b"keep").unwrap();
        let apply = enroll(&env);
        let pins = record(&env).pins;
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].reason, "reader-apply:replica");
        assert_eq!(pins[0].kind, PinKind::Operation);
        assert_eq!(
            std::fs::read(slot(&env, "reader-a")).unwrap(),
            std::fs::read(slot(&env, "reader-b")).unwrap()
        );
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert_eq!(apply.progress().bound(), 30_000);
        assert!(untouched.join("keep").exists());
    }

    #[test]
    fn reader_apply_enroll_follows_the_archive_and_replaces_only_its_slots() {
        let env = setup();
        checkpoint(&env, puts(5..=6), None);
        for name in ["reader-a", "reader-b"] {
            std::fs::create_dir_all(slot(&env, name).parent().unwrap()).unwrap();
            std::fs::write(slot(&env, name), b"previous enrollment").unwrap();
        }
        let apply = enroll(&env);
        assert_eq!(apply.progress().applied(), (6, 1_000));
        for name in ["reader-a", "reader-b"] {
            let database = Database::open_read_only(slot(&env, name)).unwrap();
            assert_eq!(database.get(6).unwrap().unwrap().payload, b"p6");
            database.close().unwrap();
        }
    }

    #[test]
    fn reader_apply_enroll_refuses_without_a_published_set() {
        let env = setup();
        let mut record = record(&env);
        record.state = SetState::Staging;
        env.meta.set_raw(
            &format!("vlite/prod/sets/{}/record.json", env.set_id),
            &serde_json::to_vec(&record).unwrap(),
        );
        let error = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1_000)
            .err()
            .unwrap();
        assert_eq!(error.code, "reader_apply_no_set");
        assert_eq!(env.pins(), 0);
        assert!(!config(&env).follower_dir.exists());
    }

    #[test]
    fn reader_apply_enroll_releases_own_stale_pins() {
        let env = setup();
        let older = extra_set(&env, false, SetState::Published);
        for id in [&env.set_id, &older] {
            env.sets
                .pin(id, "reader-apply:replica", PinKind::Operation, 1)
                .unwrap();
            env.sets
                .pin(id, "reader-apply:other", PinKind::Operation, 1)
                .unwrap();
        }
        let _apply = enroll(&env);
        for set in env.sets.list().unwrap().sets {
            let record = set.record.unwrap();
            assert!(
                record
                    .pins
                    .iter()
                    .any(|pin| pin.reason == "reader-apply:other")
            );
            assert_eq!(
                record
                    .pins
                    .iter()
                    .filter(|pin| pin.reason == "reader-apply:replica")
                    .count(),
                usize::from(set.set_id == env.set_id)
            );
        }
    }

    #[test]
    fn reader_apply_enroll_refuses_over_capacity_before_download() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let env = setup();
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        env.data.hook(Op::Get, "/objects/", move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let mut config = config(&env);
        config.capacity_bytes = 1;
        let error = ReaderApply::enroll_with(env.sets.clone(), config, "replica", 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "reader_capacity_exceeded");
        assert_eq!(reads.load(Ordering::SeqCst), 0);
        assert_eq!(env.pins(), 0);
        assert!(!slot(&env, "reader-a").parent().unwrap().exists());
        assert!(!slot(&env, "reader-b").parent().unwrap().exists());
    }

    #[test]
    fn reader_apply_enroll_refuses_insufficient_space() {
        let env = setup();
        cloud::FREE_BYTES.with(|free| free.set(Some(Some(0))));
        let result = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1);
        cloud::FREE_BYTES.with(|free| free.set(None));
        assert_eq!(result.err().unwrap().code, "restore_insufficient_space");
        assert_eq!(env.pins(), 0);
        assert!(!slot(&env, "reader-a").parent().unwrap().exists());
    }

    #[test]
    fn reader_apply_enroll_failure_releases_pin_and_slots() {
        let env = setup();
        env.data.fault(Op::Get, "/objects/", Fault::Refuse, 0, 1);
        let error = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "cloud_store_failed");
        assert_eq!(env.pins(), 0);
        for name in ["reader-a", "reader-b"] {
            assert!(!slot(&env, name).parent().unwrap().exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn reader_apply_enroll_refuses_symlinked_slot() {
        let env = setup();
        std::fs::create_dir_all(config(&env).follower_dir).unwrap();
        std::os::unix::fs::symlink(env.dir.path(), slot(&env, "reader-a").parent().unwrap())
            .unwrap();
        let error = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "reader_apply_invalid");
        assert!(env.dir.path().join("source.vlite").exists());
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn reader_apply_step_applies_swaps_and_confirms() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint(&env, puts(5..=6), None);
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        assert_eq!(apply.progress().applied(), (6, 2_000));
        assert_eq!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(6)
                .unwrap()
                .unwrap()
                .payload,
            b"p6"
        );
        // The old served slot is now writable; the new slot is still served.
        Database::open(slot(&env, "reader-a"))
            .unwrap()
            .close()
            .unwrap();
        assert!(matches!(
            Database::open(slot(&env, "reader-b")),
            Err(crate::Error::Locked)
        ));
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        checkpoint(&env, puts(7..=8), None);
        assert_eq!(apply.step(&service, 4_000), Step::Swapped);
        assert_eq!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(8)
                .unwrap()
                .unwrap()
                .payload,
            b"p8"
        );
        Database::open(slot(&env, "reader-b"))
            .unwrap()
            .close()
            .unwrap();
    }

    #[test]
    fn reader_apply_step_current_confirms() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert_eq!(apply.step(&service, 2_000), Step::Confirmed);
        assert_eq!(apply.progress().applied(), (4, 2_000));
        assert_eq!(apply.progress().epoch(), None);
    }

    #[test]
    fn ha_reader_with_isolated_pins_writes_only_its_reader_pin_objects() {
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        use cloud::{ObjectStore, StoreError, fake::Scoped};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let prefix = "vlite/prod/";
        let meta = Arc::new(Scoped::new(
            env.meta.clone(),
            Some(format!("{prefix}reader-pins/")),
            prefix,
        ));
        let data = Arc::new(Scoped::new(env.data.clone(), None, prefix));
        let reader_sets = || cloud::Sets::new(meta.clone(), data.clone(), false, prefix.into());
        for (store, scoped) in [(&env.meta, &meta), (&env.data, &data)] {
            let sibling = "vlite/production/canary";
            store.set_raw(sibling, b"sibling");
            assert!(matches!(
                scoped.get(sibling, 64),
                Err(StoreError::Failed(_))
            ));
            assert!(scoped.download(sibling, &mut Vec::new(), 64).is_err());
            for path in ["", "vlite/prod", "vlite/production/"] {
                assert!(scoped.list_page(path, None, 1).is_err());
            }
            assert!(!scoped.take_denials().is_empty());
        }
        let control = || -> Vec<(String, Vec<u8>)> {
            env.meta
                .names()
                .into_iter()
                .filter(|name| !name.starts_with("vlite/prod/reader-pins/"))
                .map(|name| {
                    let bytes = env.meta.raw(&name).unwrap();
                    (name, bytes)
                })
                .collect()
        };
        let reader_pins = || {
            let mut reasons: Vec<String> = env
                .sets
                .reader_pins()
                .unwrap()
                .into_iter()
                .map(|(_, pin)| pin.reason)
                .collect();
            reasons.sort();
            reasons
        };
        // The legacy record pin needs a set record write and is refused.
        let error = ReaderApply::enroll_with(reader_sets(), config(&env), "replica", 1_000)
            .err()
            .unwrap();
        assert_eq!(error.code, "cloud_store_failed");
        assert!(matches!(meta.take_denials().as_slice(), [name] if name.ends_with("/record.json")));
        // A stale pin of this replica is replaced; another replica's stays.
        let stale = env
            .sets
            .pin_reader(&env.set_id, "reader-apply:replica", 1)
            .unwrap();
        env.sets
            .pin_reader(&env.set_id, "reader-apply:other", 1)
            .unwrap();
        let before = control();
        assert!(
            before
                .iter()
                .any(|(name, _)| name.ends_with("authority.json"))
        );
        let mut config = config(&env);
        config.isolated_pins = true;
        let apply = ReaderApply::enroll_with(reader_sets(), config, "replica", 1_000)
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        assert_eq!(apply.progress().applied(), (6, 1_000));
        assert_eq!(env.pins(), 0);
        assert_eq!(
            reader_pins(),
            ["reader-apply:other", "reader-apply:replica"]
        );
        assert!(
            env.sets
                .reader_pins()
                .unwrap()
                .iter()
                .all(|(_, pin)| pin.id != stale.id)
        );
        assert_eq!(control(), before);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint_ha(&env, &authority, &claim, 7..=8);
        let before = control();
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        assert_eq!(apply.progress().applied(), (8, 2_000));
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        apply.stop();
        assert_eq!(control(), before);
        assert_eq!(env.pins(), 0);
        assert_eq!(reader_pins(), ["reader-apply:other"]);
        // Background reads and best-effort releases must also stay within scope.
        assert_eq!(meta.take_denials(), Vec::<String>::new());
        assert_eq!(data.take_denials(), Vec::<String>::new());
    }

    #[test]
    fn ha_reader_enrollment_is_refused_while_its_grants_have_not_taken_effect() {
        // design-tenant-provisioning ITEM-013 (policy lag), offline model
        // only: a grant that has not taken effect yet is a refused store
        // request (`StoreError::Failed`, as the Azure classifier maps a 403).
        // While any needed access is refused, enrollment fails closed: no
        // pin is written, no follower slot exists and no `ReaderApply` is
        // returned (the binary exits before serving). No propagation bound
        // is assumed: each refused attempt is the same. Only a fresh
        // enrollment (a restart) after access takes effect recovers. This
        // does not show Azure RBAC/ABAC, mounts or propagation timing.
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let config = || {
            let mut config = config(&env);
            config.isolated_pins = true;
            config
        };
        let control = || -> Vec<(String, Vec<u8>)> {
            env.meta
                .names()
                .into_iter()
                .filter(|name| !name.starts_with("vlite/prod/reader-pins/"))
                .map(|name| {
                    let bytes = env.meta.raw(&name).unwrap();
                    (name, bytes)
                })
                .collect()
        };
        let pins = || -> Vec<(String, String)> {
            let mut pins: Vec<_> = env
                .sets
                .reader_pins()
                .unwrap()
                .into_iter()
                .map(|(_, pin)| (pin.id, pin.reason))
                .collect();
            pins.sort();
            pins
        };
        let slots =
            || ["reader-a", "reader-b"].map(|name| config().follower_dir.join(name).exists());
        // A pin left by this replica's previous process.
        let stale = env
            .sets
            .pin_reader(&env.set_id, "reader-apply:replica", 1)
            .unwrap();
        let control_before = control();
        let pins_before = pins();
        let refused = |sets: cloud::Sets, code: &str, pins_after: &[(String, String)]| {
            let error = ReaderApply::enroll_with(sets, config(), "replica", 1_000)
                .err()
                .expect("enrollment must be refused while access is denied");
            assert_eq!(error.code, code, "{}", error.message);
            assert_eq!(control(), control_before);
            assert_eq!(pins(), pins_after);
            assert_eq!(slots(), [false, false]);
        };
        let denied = |writable: Option<&str>| {
            cloud::Sets::new(
                Arc::new(cloud::fake::Scoped::new(
                    env.meta.clone(),
                    writable.map(Into::into),
                    "vlite/prod/",
                )),
                Arc::new(cloud::fake::Scoped::new(
                    env.data.clone(),
                    None,
                    "vlite/prod/",
                )),
                false,
                "vlite/prod/".into(),
            )
        };
        // Read access effective, pin-write access not yet: every attempt is
        // refused alike, however often it is retried.
        for _ in 0..3 {
            refused(denied(None), "cloud_store_failed", &pins_before);
        }
        // Pin create effective but delete not yet: the stale pin cannot be
        // replaced, so no second pin of this replica is taken.
        env.meta
            .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
        refused(
            denied(Some("vlite/prod/reader-pins/")),
            "cloud_store_failed",
            &pins_before,
        );
        // Coordination reads not yet effective (the authority read fails
        // before anything is listed or pinned).
        env.meta
            .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
        refused(
            cloud::fake::reader_view(&env.meta, &env.data, "vlite/prod/"),
            "writer_authority_unavailable",
            &pins_before,
        );
        // Data reads not yet effective: the stale pin is released, the new
        // pin is taken, then withdrawn with its slots when the fetch fails.
        env.data.fault(Op::Get, "", Fault::Refuse, 0, 1);
        refused(
            cloud::fake::reader_view(&env.meta, &env.data, "vlite/prod/"),
            "cloud_store_failed",
            &[],
        );
        // Once the scoped grants take effect, a fresh enrollment replaces the
        // stale pin and follows; nothing outside `reader-pins/` is written.
        let apply = ReaderApply::enroll_with(
            cloud::fake::reader_view(&env.meta, &env.data, "vlite/prod/"),
            config(),
            "replica",
            2_000,
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        assert_eq!(apply.progress().applied(), (6, 2_000));
        let held = pins();
        assert_eq!(held.len(), 1);
        assert_ne!(held[0].0, stale.id);
        assert_eq!(held[0].1, "reader-apply:replica");
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        apply.stop();
        assert_eq!(control(), control_before);
        assert!(pins().is_empty());
    }

    /// An isolated-pin HA reader of `env`, enrolled at simulated time 1_000.
    fn enroll_isolated(env: &Env) -> ReaderApply {
        let mut config = config(env);
        config.isolated_pins = true;
        ReaderApply::enroll_clocked(
            cloud::fake::reader_view(&env.meta, &env.data, "vlite/prod/"),
            config,
            "replica",
            1_000,
            Progress::manual_clock(1_000),
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
    }

    /// design-tenant-provisioning ITEM-013: drives an isolated-pin HA
    /// reader of `env` (checkpointed to sequence 6) into the state of
    /// `ha_reader_denied_data_reads_after_enrollment_fails_closed_and_cleans_its_pin`
    /// with pin delete refused: its data read is refused after enrollment,
    /// the failure-time, shutdown and drop releases are all refused, and the
    /// replica never re-enrolls. Returns the retained `reader-apply:replica`
    /// pin id; no fault is left armed. Used by the control-owned
    /// `recover_pins` regression in `tenant_provisioning::tests`.
    pub(in crate::server) fn leave_denied_reader_pin(
        env: &Env,
        authority: &crate::server::authority::AuthorityStore,
        claim: &crate::server::authority::Claim,
    ) -> String {
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        let apply = enroll_isolated(env);
        let service = reader(&slot(env, "reader-a")).with_reader_apply(&apply);
        checkpoint_ha(env, authority, claim, 7..=8);
        env.data.fault(Op::Get, "", Fault::Refuse, 0, 1);
        env.meta
            .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 3);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        apply.stop();
        drop(service);
        let left: Vec<_> = env
            .sets
            .reader_pins()
            .unwrap()
            .into_iter()
            .filter(|(_, pin)| pin.reason == "reader-apply:replica")
            .map(|(_, pin)| pin.id)
            .collect();
        assert_eq!(left.len(), 1, "the denied release must retain one pin");
        left.into_iter().next().unwrap()
    }

    fn reader_pin_reasons(env: &Env) -> Vec<String> {
        env.sets
            .reader_pins()
            .unwrap()
            .into_iter()
            .map(|(_, pin)| pin.reason)
            .collect()
    }

    async fn error_code(service: &Service, uri: &str) -> (StatusCode, serde_json::Value) {
        let response = router(service.clone())
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }

    #[tokio::test]
    async fn ha_reader_denied_coordination_reads_after_enrollment_retries_until_stale() {
        // design-tenant-provisioning ITEM-013 (policy lag after enrollment),
        // offline model only: the reader's authority read is refused
        // (`StoreError::Failed`, as the Azure classifier maps a 403) after it
        // enrolled. The authority store maps every read failure to
        // `writer_authority_unavailable`, so the follower retries: it does
        // not latch a failure, keeps serving its verified generation and
        // keeps its pin, but it confirms nothing, so the staleness bound
        // alone fails reads and readiness closed. When the read is allowed
        // again the next step catches up without a restart. Simulated `now`
        // values drive the bound; this says nothing about Azure enforcement
        // or propagation timing. A manual local clock drives the bound.
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let apply = enroll_isolated(&env);
        assert_eq!(apply.progress().applied(), (6, 1_000));
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint_ha(&env, &authority, &claim, 7..=8);
        env.meta
            .fault(Op::Get, "authority.json", Fault::Refuse, 0, 3);
        for now in [2_000, 20_000, 31_001] {
            apply.progress().set_clock_ms(now);
            assert_eq!(apply.step(&service, now), Step::Retry, "{now}");
            assert_eq!(apply.progress().applied(), (6, 1_000));
            assert!(apply.progress().failure().is_none());
            assert_eq!(reader_pin_reasons(&env), ["reader-apply:replica"]);
        }
        // Fresh up to the bound (age == bound), stale one millisecond later.
        apply.progress().set_clock_ms(31_000);
        assert!(!service.reader_stale(0));
        apply.progress().set_clock_ms(31_001);
        assert!(service.reader_stale(0));
        // Over HTTP reads and readiness refuse as stale, not as failed;
        // status reports it.
        for uri in ["/ready", "/v1/vectors/6"] {
            let (code, body) = error_code(&service, uri).await;
            assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
            assert_eq!(body["error"]["code"], "reader_stale", "{uri}");
        }
        let (code, body) = error_code(&service, "/v1/admin/serve-status").await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(body["reader"]["stale"], true);
        assert_eq!(body["reader"]["failed"], false);
        // Access takes effect again: the next step applies and confirms.
        apply.progress().set_clock_ms(40_000);
        assert_eq!(apply.step(&service, 40_000), Step::Swapped);
        assert_eq!(apply.progress().applied(), (8, 40_000));
        assert_eq!(apply.progress().epoch(), Some(claim.epoch));
        apply.progress().set_clock_ms(70_000);
        assert!(!service.reader_stale(0));
        assert_eq!(status(&service, "/v1/vectors/8").await, StatusCode::OK);
        assert_eq!(status(&service, "/ready").await, StatusCode::OK);
        apply.stop();
        assert!(reader_pin_reasons(&env).is_empty());
    }

    #[tokio::test]
    async fn ha_reader_denied_data_reads_after_enrollment_fails_closed_and_cleans_its_pin() {
        // design-tenant-provisioning ITEM-013 (policy lag after enrollment),
        // offline model only: after enrollment the reader's archive data
        // reads are refused (`StoreError::Failed`, a classified 403) while a
        // newer checkpoint is pending. That is a permanent follower failure:
        // readiness answers `reader_apply_failed` at once, no further store
        // call is made even after access returns (only a restart
        // re-enrolls), and the last verified generation is still read until
        // the staleness bound, after which reads refuse as stale. The pin is
        // released on failure; if the pin delete is refused as well, the pin
        // stays as cleanup debt through `stop` and only the next enrollment
        // of the same replica, once its delete is allowed, replaces it.
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        for pin_delete_denied in [false, true] {
            let (env, authority, claim) = setup_ha();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let apply = enroll_isolated(&env);
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            checkpoint_ha(&env, &authority, &claim, 7..=8);
            env.data.fault(Op::Get, "", Fault::Refuse, 0, 1);
            if pin_delete_denied {
                env.meta
                    .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 3);
            }
            assert_eq!(apply.step(&service, 2_000), Step::Failed);
            assert_eq!(
                apply.progress().failure().as_deref(),
                Some("cloud_store_failed")
            );
            assert_eq!(apply.progress().applied(), (6, 1_000));
            assert_eq!(
                reader_pin_reasons(&env).len(),
                usize::from(pin_delete_denied)
            );
            // Access returns, but the failure is latched: no store call.
            let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let seen = called.clone();
            env.meta.hook(Op::Get, "", move || {
                seen.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            assert_eq!(apply.step(&service, 3_000), Step::Stopped);
            assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
            // Readiness fails closed immediately; reads of the last verified
            // generation stay within the bound, then refuse as stale.
            let (code, body) = error_code(&service, "/ready").await;
            assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(body["error"]["code"], "reader_apply_failed");
            apply.progress().set_clock_ms(31_000);
            assert!(!service.reader_stale(0));
            apply.progress().set_clock_ms(31_001);
            assert!(service.reader_stale(0));
            let (code, body) = error_code(&service, "/v1/vectors/6").await;
            assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(body["error"]["code"], "reader_stale");
            // `stop` (shutdown, then drop) retries the release; a delete
            // still refused through both attempts keeps the pin, which a
            // fresh enrollment of this replica replaces once allowed.
            apply.stop();
            assert_eq!(
                reader_pin_reasons(&env).len(),
                usize::from(pin_delete_denied)
            );
            if pin_delete_denied {
                let stale = env.sets.reader_pins().unwrap()[0].1.id.clone();
                drop(service);
                let again = enroll_isolated(&env);
                let pins = env.sets.reader_pins().unwrap();
                assert_eq!(pins.len(), 1);
                assert_ne!(pins[0].1.id, stale);
                assert_eq!(again.progress().applied(), (8, 1_000));
                again.stop();
                assert!(reader_pin_reasons(&env).is_empty());
            }
        }
    }

    #[test]
    fn ha_reader_enrolls_at_head_swaps_and_retries_authority_outages() {
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        checkpoint_ha(&env, &authority, &claim, 7..=8);
        let apply = enroll(&env);
        assert_eq!(apply.progress().applied(), (8, 1_000));
        assert_eq!(apply.progress().epoch(), Some(claim.epoch));
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint_ha(&env, &authority, &claim, 9..=10);
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, 0, 1);
        assert_eq!(apply.step(&service, 2_000), Step::Retry);
        assert_eq!(apply.progress().applied(), (8, 1_000));
        assert_eq!(apply.step(&service, 3_000), Step::Swapped);
        assert_eq!(apply.progress().applied(), (10, 3_000));
        assert_eq!(apply.progress().epoch(), Some(claim.epoch));
        assert_eq!(apply.step(&service, 4_000), Step::Confirmed);
        env.meta.remove("vlite/prod/authority.json");
        assert_eq!(apply.step(&service, 5_000), Step::Failed);
        assert_eq!(
            apply.progress().failure().as_deref(),
            Some("writer_authority_missing")
        );
    }

    #[test]
    fn ha_reader_frozen_base_is_not_a_freshness_confirmation() {
        // An existing follower keeps its earlier confirmation's anchor.
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let apply = enroll_manual(&env);
        assert_eq!(apply.progress().applied(), (6, 1_000));
        let current = authority.read().unwrap();
        let recovering = authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        apply.progress().set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 2_000), Step::Confirmed);
        assert_eq!(apply.progress().applied(), (6, 1_000));
        apply.progress().set_clock_ms(40_000);
        let progress = apply.progress();
        assert_eq!(
            progress.freshness(progress.observation()).age_ms,
            Some(39_000)
        );
        // The frozen base keeps the old epoch, below the recovering record's.
        assert_eq!(apply.progress().epoch(), Some(claim.epoch));
        assert!(recovering.record.epoch > claim.epoch);
    }

    #[tokio::test]
    async fn ha_replacement_reader_on_a_frozen_base_is_unconfirmed_until_a_serving_head() {
        // ITEM-039/ITEM-020: a replacement reader enrolling (non-strict)
        // from a recovering authority still serves the frozen base it
        // verified, at its epoch and as its anti-regression floor, but the
        // base confirms no freshness: readiness and reads refuse as stale,
        // and neither repeated steps nor restarts on the base renew it. A
        // later verified serving successor confirms it without a restart.
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let current = authority.read().unwrap();
        let recovering = authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        assert_eq!(recovering.record.base.as_ref().unwrap().sequence, 6);
        let enroll_at = |at: u64| {
            ReaderApply::enroll_clocked(
                env.sets.clone(),
                config(&env),
                "replica",
                at,
                Progress::manual_clock(at),
            )
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
        };
        for at in [1_000, 31_001, 90_000] {
            let apply = enroll_at(at);
            let progress = apply.progress();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            assert!(service.reader_stale(at), "enrolled at {at}");
            assert_eq!(progress.applied(), (6, 0), "{at}");
            assert_eq!(progress.epoch(), Some(claim.epoch), "{at}");
            let freshness = progress.freshness(progress.observation());
            assert_eq!((freshness.age_ms, freshness.stale), (None, true), "{at}");
            for uri in ["/ready", "/v1/vectors/6"] {
                let (code, body) = error_code(&service, uri).await;
                assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{at} {uri}");
                assert_eq!(body["error"]["code"], "reader_stale", "{at} {uri}");
            }
            let (code, body) = error_code(&service, "/v1/admin/serve-status").await;
            assert_eq!(code, StatusCode::OK);
            assert_eq!(body["reader"]["stale"], true, "{at}");
            assert_eq!(body["reader"]["age_ms"], serde_json::Value::Null, "{at}");
            assert_eq!(body["reader"]["failed"], false, "{at}");
            // Repeated steps on the frozen base confirm nothing.
            for later in [at + 1_000, at + 2_000] {
                progress.set_clock_ms(later);
                assert_eq!(apply.step(&service, later), Step::Confirmed, "{later}");
                assert_eq!(progress.applied(), (6, 0), "{later}");
                assert!(service.reader_stale(later), "{later}");
            }
            apply.stop();
            drop(service);
        }
        let apply = enroll_at(100_000);
        let progress = apply.progress();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert!(service.reader_stale(100_000));
        let successor = strict_successor(&env, &authority);
        assert!(successor.epoch >= recovering.record.epoch);
        let serving = authority.read().unwrap();
        let sequence = serving.record.head.as_ref().unwrap().sequence;
        assert!(sequence > 6);
        // The verified base stays the floor: a regressing head is refused.
        let mut regressed = serving.record.clone();
        regressed.head.as_mut().unwrap().sequence = 5;
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&regressed).unwrap(),
        );
        progress.set_clock_ms(105_000);
        assert_eq!(apply.step(&service, 105_000), Step::Retry);
        assert_eq!(progress.applied(), (6, 0));
        assert!(service.reader_stale(105_000));
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&serving.record).unwrap(),
        );
        // The serving successor confirms, without a restart.
        progress.set_clock_ms(110_000);
        assert_eq!(apply.step(&service, 110_000), Step::Swapped);
        assert_eq!(progress.applied(), (sequence, 110_000));
        assert_eq!(progress.epoch(), Some(successor.epoch));
        assert!(!service.reader_stale(110_000));
        assert_eq!(status(&service, "/ready").await, StatusCode::OK);
        assert_eq!(status(&service, "/v1/vectors/8").await, StatusCode::OK);
        apply.stop();
    }

    #[test]
    fn ha_reader_reseeds_for_replaced_or_regressed_head() {
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        for replaced in [false, true] {
            let (env, authority, claim) = setup_ha();
            let baseline = authority.read().unwrap();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let apply = enroll(&env);
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let mut current = baseline.record;
            if replaced {
                current.head.as_mut().unwrap().set_id = cloud::new_set_id(1).unwrap();
            }
            env.meta.set_raw(
                "vlite/prod/authority.json",
                &serde_json::to_vec(&current).unwrap(),
            );
            assert_eq!(
                apply.step(&service, 2_000),
                if replaced { Step::Retry } else { Step::Failed }
            );
            if replaced {
                assert!(apply.progress().failure().is_none());
                assert_eq!(env.pins(), 1);
            } else {
                assert_eq!(
                    apply.progress().failure().as_deref(),
                    Some("the archive head moved backwards")
                );
            }
        }
    }

    #[test]
    fn authority_without_head_refuses_legacy_fallback() {
        use crate::server::authority::AuthorityStore;
        let env = setup();
        let archive = env.sets.open_archive(&env.set_id).unwrap();
        let (store, prefix) = env.sets.coordination();
        AuthorityStore::new(store, prefix)
            .create(
                &archive.manifest.installation_id,
                "scope",
                archive.manifest.source_lineage.as_ref().unwrap(),
            )
            .unwrap();
        let error = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "reader_apply_no_set");
    }

    #[test]
    fn ha_reader_refuses_non_ha_or_mismatched_manifest() {
        use crate::server::cloud_recovery::tests::setup_ha;
        for legacy in [false, true] {
            let (env, authority, _) = setup_ha();
            let mut observed = authority.read().unwrap();
            if legacy {
                let key = format!("vlite/prod/sets/{}/manifest.json", env.set_id);
                let envelope: serde_json::Value =
                    serde_json::from_slice(&env.data.raw(&key).unwrap()).unwrap();
                let bytes = serde_json::to_vec(&envelope["manifest"]).unwrap();
                let digest = cloud::sha_hex(&bytes);
                env.data.set_raw(&key, &bytes);
                let mut record = record(&env);
                record.manifest_sha256 = digest.clone();
                env.meta.set_raw(
                    &format!("vlite/prod/sets/{}/record.json", env.set_id),
                    &serde_json::to_vec(&record).unwrap(),
                );
                observed.record.head.as_mut().unwrap().manifest_sha256 = digest;
            } else {
                observed.record.head.as_mut().unwrap().manifest_sha256 = "f".repeat(64);
            }
            env.meta.set_raw(
                "vlite/prod/authority.json",
                &serde_json::to_vec(&observed.record).unwrap(),
            );
            let error = ReaderApply::enroll_with(env.sets.clone(), config(&env), "replica", 1)
                .err()
                .unwrap();
            assert_eq!(error.code, "reader_apply_reseed_required");
            assert_eq!(env.pins(), 0);
        }
    }

    #[test]
    fn reader_apply_step_newer_set_without_authority_still_requires_reseed() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        extra_set(&env, true, SetState::Published);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(
            apply.progress().failure().as_deref(),
            Some("a newer published set needs a re-seed")
        );
        assert_eq!(env.pins(), 0);
    }

    fn publish_rollover(
        env: &Env,
        authority: &crate::server::authority::AuthorityStore,
        claim: &crate::server::authority::Claim,
    ) -> cloud::HaManifest {
        let current = authority.read().unwrap();
        let mut manifest = env
            .sets
            .open_archive_ha_at(current.record.head.as_ref().unwrap())
            .unwrap()
            .manifest;
        let uploads: Vec<_> = manifest
            .manifest
            .objects
            .iter()
            .map(|entry| {
                cloud::Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    env.data
                        .raw(&format!(
                            "vlite/prod/sets/{}/objects/{}",
                            manifest.manifest.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        manifest.manifest.set_id = cloud::new_set_id(3_000).unwrap();
        env.sets
            .publish_ha(
                authority,
                claim,
                &manifest,
                &uploads,
                3_000,
                &cloud::fake::open,
            )
            .unwrap();
        manifest
    }

    #[tokio::test]
    async fn reader_apply_rollover_success_and_equal_sequence() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        for advance in [false, true] {
            let (env, authority, claim) = setup_strict_ha();
            let apply = strict_attempt(&env, strict_config(&env)).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let old = std::fs::read(slot(&env, "reader-a")).unwrap();
            let predecessor = apply.progress().observation().unwrap();
            let (set, pin) = env.sets.reader_pins().unwrap().pop().unwrap();
            let old_pin = PinnedSet::new(&set, &pin.id);
            assert_eq!(predecessor.pinned, Some(old_pin));
            let manifest = publish_rollover(&env, &authority, &claim);
            if advance {
                checkpoint_ha(&env, &authority, &claim, 5..=6);
            }
            let point = crate::server::reader_staleness::ReadPoint::default();
            point
                .scope(async {
                    service.run_read(|_| Ok(())).await.unwrap();
                    assert_eq!(apply.step(&service, 3_000), Step::Swapped);
                    let error = service.run_read(|_| Ok(())).await.unwrap_err();
                    assert_eq!(error.code, "reader_stale");
                })
                .await;
            assert_eq!(std::fs::read(slot(&env, "reader-a")).unwrap(), old);
            assert_eq!(apply.progress().applied().0, if advance { 6 } else { 4 });
            let pins = env.sets.reader_pins().unwrap();
            assert_eq!(pins.len(), 1);
            assert_eq!(pins[0].0, manifest.manifest.set_id);
            let installed = apply.progress().observation().unwrap();
            assert_ne!(installed.position(), predecessor.position());
            assert_eq!(
                installed.pinned,
                Some(PinnedSet::new(&pins[0].0, &pins[0].1.id))
            );
            assert_eq!(predecessor.pinned, Some(old_pin));
            assert!(apply.progress().failure().is_none());
            checkpoint_ha(
                &env,
                &authority,
                &claim,
                if advance { 7..=8 } else { 5..=8 },
            );
            assert_eq!(apply.step(&service, 4_000), Step::Swapped);
            assert_eq!(
                apply.progress().observation().unwrap().pinned,
                installed.pinned
            );
            assert!(
                service
                    .database
                    .read()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .get(8)
                    .unwrap()
                    .is_some()
            );
        }
    }

    #[test]
    fn rollover_cannot_reuse_the_predecessor_confirmation_after_clock_regression() {
        let (env, authority, claim) = setup_strict_ha();
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let progress = apply.progress();
        let old = progress.observation().unwrap();
        publish_rollover(&env, &authority, &claim);
        progress.set_clock_ms(2_000);
        let clock = progress.clone();
        env.data
            .hook(Op::Get, "manifest.json", move || clock.set_clock_ms(1_500));
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        let installed = progress.observation().unwrap();
        assert_ne!(installed.pinned, old.pinned);
        assert!(progress.freshness(Some(installed)).stale);
        assert!(progress.hold(installed.sequence, installed.epoch));
        assert!(progress.freshness(progress.observation()).stale);
        progress.set_clock_ms(3_000);
        assert_eq!(apply.step(&service, 3_000), Step::Confirmed);
        assert!(!progress.freshness(progress.observation()).stale);
        assert_eq!(progress.observation().unwrap().pinned, installed.pinned);
    }

    #[test]
    fn reader_apply_rollover_legacy_ha_and_repeated_sets() {
        let (env, authority, claim) = crate::server::cloud_recovery::tests::setup_ha();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        for _ in 0..2 {
            let old = std::fs::read(slot(&env, "reader-a")).unwrap();
            let manifest = publish_rollover(&env, &authority, &claim);
            let served = service.clone();
            env.data.hook(
                Op::Get,
                &manifest
                    .manifest
                    .objects
                    .iter()
                    .find(|entry| entry.role == cloud::ROLE_DATABASE)
                    .unwrap()
                    .sha256,
                move || {
                    assert!(
                        served
                            .database
                            .read()
                            .unwrap()
                            .as_ref()
                            .unwrap()
                            .get(4)
                            .unwrap()
                            .is_some()
                    );
                },
            );
            assert_eq!(apply.step(&service, 3_000), Step::Swapped);
            assert_eq!(apply.progress().applied().0, 4);
            assert_eq!(env.sets.reader_pins().unwrap().len(), 0);
            let listing = env.sets.list().unwrap();
            let pins: Vec<_> = listing
                .sets
                .iter()
                .filter_map(|set| set.record.as_ref())
                .filter(|record| !record.pins.is_empty())
                .collect();
            assert_eq!(pins.len(), 1);
            assert_eq!(pins[0].set_id, manifest.manifest.set_id);
            assert_eq!(std::fs::read(slot(&env, "reader-a")).unwrap(), old);
        }
    }

    /// An encrypted HA writer's archive (published by the real backup
    /// runtime) is enrolled, followed and rolled over only with its key.
    #[test]
    fn planned_cut_reloads_the_named_encrypted_generation_then_confirms_only_that_handle() {
        use crate::server::backup_policy::{
            Handle,
            tests::{archiving, encrypted_ha},
        };
        const OP: &str = "1234567890abcdef1234567890abcdef";
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (env, store) = encrypted_ha(&key, archiving());
        let handle = Handle::new(&env.service);
        env.runtime.run_now(&handle).unwrap();
        let first = store.read().unwrap();
        let root = tempfile::tempdir().unwrap();
        let config = ReaderApplyConfig {
            target_file: root.path().join("target.json"),
            shared_key_file: None,
            follower_dir: root.path().join("followers"),
            capacity_bytes: cloud::MAX_DATABASE_BYTES,
            staleness_bound_ms: 10_000,
            poll_interval_ms: 100,
            isolated_pins: true,
            enrollment_target: None,
            encryption_key: Some(key.clone()),
        };
        let sets = cloud::Sets::new(
            env.meta.clone(),
            env.data.clone(),
            false,
            "vlite/prod/".into(),
        );
        let apply = ReaderApply::enroll_clocked(
            sets,
            config,
            "replica",
            1_000,
            Progress::manual_clock(1_000),
        )
        .unwrap();
        let old_slot = root.path().join("followers/reader-a/database.vlite");
        let served = Database::open_read_only_encrypted(&old_slot, &key).unwrap();
        let service = Service::try_new_with_encryption_key(served, key.clone())
            .unwrap()
            .with_serve_mode(ServeMode::Reader)
            .unwrap()
            .with_reader_apply(&apply);
        let progress = apply.progress();
        store.request_cut(&first, OP).unwrap();
        env.runtime.run_now(&handle).unwrap();
        let published = store.read().unwrap();
        let head = published.record.head.as_ref().unwrap();
        let predecessor = first.record.head.unwrap();
        assert_ne!(head.set_id, predecessor.set_id);
        assert_eq!(head.chain_sha256, predecessor.chain_sha256);
        let (_, claim) = env.service.writer_fence.authority().unwrap();
        let bytes = env
            .service
            .database
            .read()
            .unwrap()
            .as_ref()
            .unwrap()
            .maintenance_image()
            .unwrap()
            .1;
        let frozen = store
            .seal_cut(
                &published,
                claim,
                OP,
                &head.chain_sha256,
                bytes,
                head.sequence,
            )
            .unwrap();
        let meta = env.meta.clone();
        let pin_prefix = format!("vlite/prod/reader-pins/{}/", head.set_id);
        let prefix = pin_prefix.clone();
        env.data
            .hook(cloud::fake::Op::Get, "manifest.json", move || {
                let pin = meta
                    .names()
                    .into_iter()
                    .find(|p| p.starts_with(&prefix))
                    .unwrap();
                meta.remove(&pin);
            });
        progress.set_clock_ms(1_500);
        assert_eq!(apply.step(&service, 1_500), Step::Retry);
        assert_eq!(progress.applied().1, 1_000);
        // The job can finish during restore. Only an unchanged sealed
        // predecessor and binding survive that transition.
        let finish_during_restore = |change_binding| {
            let meta = env.meta.clone();
            let job =
                crate::server::authority::AuthorityStore::new(meta.clone(), "vlite/prod/".into());
            let handoff = job.read().unwrap();
            env.data
                .hook(cloud::fake::Op::Get, "manifest.json", move || {
                    let cut = handoff.record.sealed_cut().unwrap();
                    let mut ready = job
                        .maintenance_ready(
                            &handoff,
                            OP,
                            cut.head.sequence,
                            &"d".repeat(64),
                            crate::server::authority::MaintenanceOutcome::Compacted,
                        )
                        .unwrap();
                    if change_binding {
                        ready.record.binding = Some("b".repeat(32));
                        ready.record.validate().unwrap();
                        meta.set_raw(
                            "vlite/prod/authority.json",
                            &serde_json::to_vec(&ready.record).unwrap(),
                        );
                    }
                });
        };
        finish_during_restore(true);
        progress.set_clock_ms(1_750);
        assert_eq!(apply.step(&service, 1_750), Step::Retry);
        assert_eq!(progress.applied().1, 1_000);
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&frozen.record).unwrap(),
        );
        finish_during_restore(false);
        progress.set_clock_ms(2_000);
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        let ready = store.read().unwrap();
        assert_ne!(ready.etag, frozen.etag);
        assert_eq!(ready.record.sealed_cut(), frozen.record.sealed_cut());
        let pin = env
            .meta
            .names()
            .into_iter()
            .find(|p| p.starts_with(&pin_prefix))
            .unwrap();
        let saved = env.meta.raw(&pin).unwrap();
        env.meta.remove(&pin);
        progress.set_clock_ms(4_000);
        assert_eq!(apply.step(&service, 4_000), Step::Retry);
        env.meta.set_raw(&pin, &saved);
        let manifest = format!("vlite/prod/sets/{}/manifest.json", head.set_id);
        let saved = env.data.raw(&manifest).unwrap();
        env.data.remove(&manifest);
        progress.set_clock_ms(6_000);
        assert_eq!(apply.step(&service, 6_000), Step::Retry);
        assert_eq!(progress.applied().1, 2_000);
        env.data.set_raw(&manifest, &saved);
        for at in [9_000, 16_000, 23_000, 30_000] {
            progress.set_clock_ms(at);
            assert_eq!(apply.step(&service, at), Step::Confirmed);
            assert_eq!(progress.applied(), (head.sequence, at));
            assert_eq!(progress.epoch(), Some(head.epoch));
            assert!(!service.reader_stale(at));
        }
        // Equal ciphertext and position do not identify the selected set.
        service
            .swap_reader_generation(Database::open_read_only_encrypted(&old_slot, &key).unwrap())
            .unwrap();
        progress.set_clock_ms(41_000);
        assert_eq!(apply.step(&service, 41_000), Step::Retry);
        assert!(service.reader_stale(41_000));
        store.maintenance_discard(&ready, OP).unwrap();
        progress.set_clock_ms(45_000);
        let _ = apply.step(&service, 45_000);
        assert_eq!(progress.applied().1, 30_000);
        assert!(service.reader_stale(45_000));
        apply.stop();
    }

    #[test]
    fn encrypted_follower_reselects_a_later_seal_without_observing_serving() {
        use serde_json::json;

        use crate::server::{
            authority::{AuthorityStore, Phase, Planned},
            backup_policy::{
                Handle,
                tests::{ENCRYPTED_MARKER, archiving, encrypted_ha},
            },
            writer_fence::{State, WriterFence},
        };
        const AUTHORITY: &str = "vlite/prod/authority.json";
        const OP_A: &str = "1234567890abcdef1234567890abcdef";
        const OP_B: &str = "abcdef1234567890abcdef1234567890";
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (mut env, store) = encrypted_ha(&key, archiving());
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let sets = cloud::Sets::new(
            env.meta.clone(),
            env.data.clone(),
            false,
            "vlite/prod/".into(),
        );
        let root = tempfile::tempdir().unwrap();
        let followers = root.path().join("followers");
        let apply = ReaderApply::enroll_clocked(
            sets.clone(),
            ReaderApplyConfig {
                target_file: root.path().join("target.json"),
                shared_key_file: None,
                follower_dir: followers.clone(),
                capacity_bytes: cloud::MAX_DATABASE_BYTES,
                staleness_bound_ms: 10_000,
                poll_interval_ms: 100,
                isolated_pins: true,
                enrollment_target: None,
                encryption_key: Some(key.clone()),
            },
            "replica",
            1_000,
            Progress::manual_clock(1_000),
        )
        .unwrap();
        let slot_a = followers.join("reader-a").join("database.vlite");
        let service = Service::try_new_with_encryption_key(
            Database::open_read_only_encrypted(&slot_a, &key).unwrap(),
            key.clone(),
        )
        .unwrap()
        .with_serve_mode(ServeMode::Reader)
        .unwrap()
        .with_reader_apply(&apply);
        let progress = apply.progress();
        let poll = |at| {
            progress.set_clock_ms(at);
            apply.step(&service, at)
        };
        let seal = |env: &crate::server::backup_policy::tests::Env, op| {
            let current = store.read().unwrap();
            assert_eq!(current.record.phase, Phase::Serving);
            store.request_cut(&current, op).unwrap();
            let (published, (digest, bytes)) = env
                .runtime
                .maintenance_baseline(&Handle::new(&env.service))
                .unwrap();
            let (_, claim) = env.service.writer_fence.authority().unwrap();
            let sequence = published.record.head.as_ref().unwrap().sequence;
            store
                .seal_cut(&published, claim, op, &digest, bytes, sequence)
                .unwrap()
        };
        let first = seal(&env, OP_A);
        let a = &first.record.sealed_cut().unwrap().head;
        assert_eq!(poll(2_000), Step::Swapped);
        assert_eq!(poll(3_000), Step::Confirmed);
        assert_eq!(progress.applied(), (a.sequence, 3_000));
        let a_pins = sets.reader_pins().unwrap();
        assert_eq!(a_pins.len(), 1);
        assert_eq!(a_pins[0].0, a.set_id);

        let mut changed = first.record.clone();
        let Some(Planned::Sealed { cut, .. }) = changed.planned.as_deref_mut() else {
            unreachable!();
        };
        cut.revision = OP_B.into();
        changed.validate().unwrap();
        env.meta
            .set_raw(AUTHORITY, &serde_json::to_vec(&changed).unwrap());
        assert_eq!(poll(14_000), Step::Retry);
        assert_eq!(progress.applied(), (a.sequence, 3_000));
        assert!(service.reader_stale(14_000));
        env.meta
            .set_raw(AUTHORITY, &serde_json::to_vec(&first.record).unwrap());

        let discarded = store
            .maintenance_discard(&store.read().unwrap(), OP_A)
            .unwrap();
        let (successor, _) = store.claim(&discarded, 15_000).unwrap();
        let target = env.service.writer_fence.authority_target().unwrap().clone();
        let fence = WriterFence::new(
            AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
            successor,
        )
        .with_target(target);
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        env.service.writer_fence = fence;
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        env.service
            .database
            .write()
            .unwrap()
            .as_mut()
            .unwrap()
            .put(500, &[1.0, 0.0, 0.0], ENCRYPTED_MARKER)
            .unwrap();
        let second = seal(&env, OP_B);
        let b = &second.record.sealed_cut().unwrap().head;
        assert_ne!(b.set_id, a.set_id);
        assert!(b.epoch > a.epoch && b.sequence > a.sequence);

        let original = serde_json::to_vec(&second.record).unwrap();
        for (field, value) in [
            ("sequence", json!(a.sequence - 1)),
            ("lineage", json!("0000000000000000")),
            (
                "bytes",
                json!(second.record.sealed_cut().unwrap().bytes + 1),
            ),
        ] {
            let mut changed = serde_json::to_value(&second.record).unwrap();
            match field {
                "sequence" => {
                    changed["base"]["sequence"] = value.clone();
                    changed["planned"]["cut"]["head"]["sequence"] = value;
                }
                "lineage" => {
                    changed["lineage"] = value.clone();
                    changed["planned"]["cut"]["lineage"] = value;
                }
                _ => changed["planned"]["cut"]["bytes"] = value,
            }
            env.meta
                .set_raw(AUTHORITY, &serde_json::to_vec(&changed).unwrap());
            store.read().unwrap();
            assert_eq!(poll(16_000), Step::Retry, "{field}");
            assert_eq!(progress.applied(), (a.sequence, 3_000));
            assert_eq!(sets.reader_pins().unwrap(), a_pins);
        }
        env.meta.set_raw(AUTHORITY, &original);
        let meta = env.meta.clone();
        env.data.hook(Op::Get, "manifest.json", move || {
            // Same record, different ETag, after the initial authority read.
            meta.set_raw(AUTHORITY, &original);
        });
        assert_eq!(poll(17_000), Step::Retry);
        assert_eq!(progress.applied(), (a.sequence, 3_000));
        assert_eq!(sets.reader_pins().unwrap(), a_pins);
        assert!(service.reader_stale(17_000));

        // The second manifest read checks the downloaded full image. Keep
        // a shared reader on that file: there are no segments to append.
        let (send, held) = std::sync::mpsc::channel();
        let data = env.data.clone();
        let clock = progress.clone();
        let job = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
        env.data.hook(Op::Get, "manifest.json", move || {
            data.hook(Op::Get, "manifest.json", move || {
                let file = std::fs::File::open(slot_a).unwrap();
                file.try_lock_shared().unwrap();
                send.send(file).unwrap();
                let frozen = job.read().unwrap();
                let cut = frozen.record.sealed_cut().unwrap();
                job.maintenance_ready(
                    &frozen,
                    OP_B,
                    cut.head.sequence,
                    &cut.head.chain_sha256,
                    crate::server::authority::MaintenanceOutcome::Original,
                )
                .unwrap();
                clock.set_clock_ms(18_750);
            });
        });
        assert_eq!(poll(18_000), Step::Swapped);
        drop(held.try_recv().unwrap());
        assert_eq!(progress.freshness(progress.observation()).age_ms, Some(750));
        assert_eq!(progress.applied(), (b.sequence, 18_000));
        assert_eq!(progress.epoch(), Some(b.epoch));
        let pins = sets.reader_pins().unwrap();
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].0, b.set_id);
        assert!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(500)
                .unwrap()
                .is_some()
        );
        assert_eq!(poll(19_000), Step::Confirmed);
        assert_eq!(progress.applied(), (b.sequence, 19_000));
    }

    #[test]
    fn encrypted_ha_reader_follows_and_rolls_over_only_with_its_key() {
        use crate::server::backup_policy::{
            Handle,
            tests::{ENCRYPTED_MARKER, archiving, encrypted_ha},
        };
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (env, _) = encrypted_ha(&key, archiving());
        let h = Handle::new(&env.service);
        env.runtime.run_now(&h).unwrap();
        let sets = cloud::Sets::new(
            env.meta.clone(),
            env.data.clone(),
            false,
            "vlite/prod/".into(),
        );
        let dir = tempfile::tempdir().unwrap();
        let config = |key: Option<crate::EncryptionKey>| ReaderApplyConfig {
            target_file: dir.path().join("target.json"),
            shared_key_file: None,
            follower_dir: dir.path().join("followers"),
            capacity_bytes: cloud::MAX_DATABASE_BYTES,
            staleness_bound_ms: 30_000,
            poll_interval_ms: 10_000,
            isolated_pins: false,
            enrollment_target: None,
            encryption_key: key,
        };
        let slot = |name: &str| {
            dir.path()
                .join("followers")
                .join(name)
                .join("database.vlite")
        };
        for absent_or_wrong in [None, Some(crate::EncryptionKey::from_bytes([8; 32]))] {
            assert!(
                ReaderApply::enroll_with(sets.clone(), config(absent_or_wrong), "replica", 1_000)
                    .is_err()
            );
            assert!(!slot("reader-a").exists());
        }
        let apply = ReaderApply::enroll_clocked(
            sets.clone(),
            config(Some(key.clone())),
            "replica",
            1_000,
            Progress::manual_clock(1_000),
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let served = Database::open_read_only_encrypted(slot("reader-a"), &key).unwrap();
        assert!(Database::open_read_only(slot("reader-a")).is_err());
        let service = Service::try_new_with_encryption_key(served, key.clone())
            .unwrap()
            .with_serve_mode(ServeMode::Reader)
            .unwrap()
            .with_reader_apply(&apply);
        let written = |ids: std::ops::RangeInclusive<u64>| {
            let mut guard = env.service.database.write().unwrap();
            let db = guard.as_mut().unwrap();
            for id in ids {
                db.put(id, &[id as f32, 0.25, 1.0], ENCRYPTED_MARKER)
                    .unwrap();
            }
        };
        let get = |id| {
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(id)
                .unwrap()
                .map(|record| record.payload.to_vec())
        };
        // ITEM-003 serving characterization through the real router: an
        // HNSW graph lives on the served handle, so a swap serves cold ANN.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let call = |uri: &str, body: Option<serde_json::Value>| {
            let request = Request::builder().uri(uri);
            let request = match body {
                Some(body) => request
                    .method("POST")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string())),
                None => request.body(Body::empty()),
            };
            rt.block_on(async {
                let response = router(service.clone())
                    .oneshot(request.unwrap())
                    .await
                    .unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, String::from_utf8_lossy(&bytes).into_owned())
            })
        };
        // The query is nearest to the highest applied id: 4, then 6, then 8.
        let search = |mode: &str| {
            let (status, body) = call(
                "/v1/search",
                Some(serde_json::json!({"vector": [8.0, 0.25, 1.0], "k": 1, "mode": mode})),
            );
            if status != StatusCode::OK {
                return (status, body);
            }
            let body: serde_json::Value = serde_json::from_str(&body).unwrap();
            (status, body["hits"][0]["id"].as_str().unwrap().to_owned())
        };
        let cold = |nearest: &str| {
            let (status, body) = search("approximate_ready");
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert!(body.contains("index_not_ready"), "{body}");
            assert_eq!(search("exact"), (StatusCode::OK, nearest.to_owned()));
            assert_eq!(call("/ready", None).0, StatusCode::OK);
        };
        let rewarm = |nearest: &str| {
            assert_eq!(search("approximate"), (StatusCode::OK, nearest.to_owned()));
            assert_eq!(
                search("approximate_ready"),
                (StatusCode::OK, nearest.to_owned())
            );
        };
        cold("4");
        rewarm("4");
        // A same-head confirmation keeps the handle and its warm graph.
        assert_eq!(apply.step(&service, 1_500), Step::Confirmed);
        assert_eq!(
            search("approximate_ready"),
            (StatusCode::OK, "4".to_owned())
        );
        // Follow: an archived checkpoint is applied under the key.
        written(5..=6);
        env.runtime.archive_now(&h).unwrap();
        assert_eq!(apply.step(&service, 2_000), Step::Swapped);
        assert_eq!(get(6).as_deref(), Some(ENCRYPTED_MARKER));
        // The swap installs a new handle without the warm graph: ready-only
        // ANN is refused while exact and readiness serve the new data.
        cold("6");
        rewarm("6");
        // Rollover: a new encrypted baseline set replaces the followed one.
        written(7..=8);
        env.runtime.run_now(&h).unwrap();
        assert_eq!(apply.step(&service, 3_000), Step::Swapped);
        assert_eq!(get(8).as_deref(), Some(ENCRYPTED_MARKER));
        cold("8");
        rewarm("8");
        // A new baseline can replace the handle even without a new commit.
        let head = || sets.read_authority().unwrap().unwrap().record.head.unwrap();
        let before = head();
        env.runtime.run_now(&h).unwrap();
        let after = head();
        assert_ne!(after.set_id, before.set_id);
        assert_eq!(after.sequence, before.sequence);
        assert_eq!(apply.step(&service, 4_000), Step::Swapped);
        assert_eq!(apply.progress().applied().0, before.sequence);
        assert_eq!(get(8).as_deref(), Some(ENCRYPTED_MARKER));
        cold("8");
        rewarm("8");
        for name in ["reader-a", "reader-b"] {
            let bytes = std::fs::read(slot(name)).unwrap();
            assert!(
                !bytes
                    .windows(ENCRYPTED_MARKER.len())
                    .any(|window| window == ENCRYPTED_MARKER),
                "{name} holds plaintext"
            );
        }
        apply.stop();
    }

    /// A plaintext archive given a database key is refused before any slot
    /// is written; without a key it enrolls as before.
    #[test]
    fn plaintext_ha_reader_refuses_a_database_key() {
        let (env, _, _) = crate::server::cloud_recovery::tests::setup_ha();
        let mut keyed = config(&env);
        keyed.encryption_key = Some(crate::EncryptionKey::from_bytes([7; 32]));
        assert!(ReaderApply::enroll_with(env.sets.clone(), keyed, "replica", 1_000).is_err());
        assert!(!slot(&env, "reader-a").exists());
        assert_eq!(enroll(&env).progress().applied().0, 4);
    }

    #[test]
    fn reader_apply_rollover_later_epoch_maintenance_and_restart() {
        use crate::server::authority::MaintenanceOutcome;
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        for outcome in [MaintenanceOutcome::Compacted, MaintenanceOutcome::Original] {
            for advance in [false, true] {
                let (env, authority, original) = setup_ha();
                if advance {
                    checkpoint_ha(&env, &authority, &original, 5..=6);
                }
                let apply = enroll_manual(&env);
                let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
                let before = apply.progress().observation();
                let old = std::fs::read(slot(&env, "reader-a")).unwrap();
                let current = authority.read().unwrap();
                let operation = "a".repeat(32);
                let frozen = authority
                    .maintenance_freeze(
                        &current,
                        current.record.epoch,
                        &current.record.revision,
                        &operation,
                    )
                    .unwrap();
                apply.progress().set_clock_ms(40_000);
                assert_eq!(apply.step(&service, 40_000), Step::Confirmed);
                assert_eq!(apply.progress().observation(), before);
                assert!(service.reader_stale(0));
                let source = std::fs::read(env.dir.path().join("source.vlite")).unwrap();
                authority
                    .maintenance_ready(
                        &frozen,
                        &operation,
                        current.record.head.as_ref().unwrap().sequence,
                        &cloud::sha_hex(&source),
                        outcome,
                    )
                    .unwrap();
                let successor = strict_successor(&env, &authority);
                assert!(successor.epoch > original.epoch);
                assert_ne!(successor.writer_id, original.writer_id);
                let sequence = authority.read().unwrap().record.head.unwrap().sequence;
                assert_eq!(apply.step(&service, 40_001), Step::Swapped);
                assert_eq!(apply.progress().applied(), (sequence, 40_001));
                assert_eq!(apply.progress().epoch(), Some(successor.epoch));
                assert!(!service.reader_stale(0));
                assert_eq!(std::fs::read(slot(&env, "reader-a")).unwrap(), old);
                assert_eq!(apply.step(&service, 40_002), Step::Confirmed);
                checkpoint_ha(&env, &authority, &successor, sequence + 1..=sequence + 2);
                assert_eq!(apply.step(&service, 40_003), Step::Swapped);
                assert_eq!(apply.progress().applied().0, sequence + 2);
                // Repeated rollover uses the adopted identity, not startup's.
                let later = strict_successor(&env, &authority);
                let latest_sequence = authority.read().unwrap().record.head.unwrap().sequence;
                assert_eq!(apply.step(&service, 40_004), Step::Swapped);
                assert_eq!(apply.progress().epoch(), Some(later.epoch));
                apply.stop();
                drop(service);
                // Restore the authoritative full baseline plus its archive.
                let restarted = enroll(&env);
                assert_eq!(restarted.progress().epoch(), Some(later.epoch));
                assert_eq!(restarted.progress().applied().0, latest_sequence);
                restarted.stop();
            }
        }
    }

    #[test]
    fn reader_apply_rollover_later_epoch_full_baseline_must_cover_served_sequence() {
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        let baseline = authority.read().unwrap().record;
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let apply = enroll_manual(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        // Bypass the publisher's floor to independently exercise the reader:
        // the new epoch archives a later head but still has a full base at 4.
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&baseline).unwrap(),
        );
        let successor = strict_successor(&env, &authority);
        let selected = authority.read().unwrap();
        assert!(successor.epoch > claim.epoch);
        assert!(selected.record.head.as_ref().unwrap().sequence > 6);
        apply.progress().set_clock_ms(40_000);
        assert_eq!(apply.step(&service, 40_000), Step::Retry);
        assert_eq!(apply.progress().observation(), before);
        assert!(apply.progress().failure().is_none());
        assert!(service.reader_stale(0));
        assert_eq!(env.pins(), 1);
        let served = service.database.read().unwrap();
        let served = served.as_ref().unwrap();
        assert!(served.get(6).unwrap().is_some());
        assert!(served.get(8).unwrap().is_none());
    }

    #[test]
    fn reader_apply_rollover_later_epoch_refusals_retry_without_confirmation() {
        use crate::server::cloud_recovery::tests::setup_ha;
        for case in [
            "installation",
            "scope",
            "lineage",
            "writer",
            "same_epoch_writer",
            "regression",
            "base_high_water",
            "frozen",
            "superseded",
        ] {
            let (env, authority, original) = setup_ha();
            let apply = enroll_manual(&env);
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            let old = std::fs::read(slot(&env, "reader-a")).unwrap();
            strict_successor(&env, &authority);
            let selected = authority.read().unwrap();
            let mut record = selected.record.clone();
            match case {
                "installation" => record.installation_id = "other".into(),
                "scope" => record.scope_id = "other".into(),
                "lineage" => record.lineage = "f".repeat(16),
                "writer" => record.writer_id = Some("f".repeat(32)),
                "same_epoch_writer" => {
                    record.epoch = original.epoch;
                    record.base = None;
                    record.head.as_mut().unwrap().epoch = original.epoch;
                }
                "regression" => record.head.as_mut().unwrap().sequence = 3,
                "base_high_water" => record.base.as_mut().unwrap().sequence = 5,
                "frozen" => {
                    authority
                        .maintenance_freeze(
                            &selected,
                            record.epoch,
                            &record.revision,
                            &"a".repeat(32),
                        )
                        .unwrap();
                }
                "superseded" => {
                    let selected_head = record.head.as_ref().unwrap();
                    let manifest = env.sets.open_archive_ha_at(selected_head).unwrap().manifest;
                    let sha = manifest
                        .manifest
                        .objects
                        .iter()
                        .find(|entry| entry.role == cloud::ROLE_DATABASE)
                        .unwrap()
                        .sha256
                        .clone();
                    let (store, prefix) = env.sets.coordination();
                    let moved = crate::server::authority::AuthorityStore::new(store, prefix);
                    env.data.hook(Op::Get, &sha, move || {
                        let current = moved.read().unwrap();
                        moved
                            .prepare_transfer(
                                &current,
                                current.record.epoch,
                                &current.record.revision,
                            )
                            .unwrap();
                    });
                }
                _ => unreachable!(),
            }
            if case != "frozen" {
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&record).unwrap(),
                );
            }
            apply.progress().set_clock_ms(40_000);
            assert_eq!(apply.step(&service, 40_000), Step::Retry, "{case}");
            assert_eq!(apply.progress().observation(), before, "{case}");
            assert!(apply.progress().failure().is_none(), "{case}");
            assert!(service.reader_stale(0), "{case}");
            assert_eq!(
                std::fs::read(slot(&env, "reader-a")).unwrap(),
                old,
                "{case}"
            );
            assert_eq!(env.pins(), 1, "{case}");
            if case != "frozen" && case != "superseded" {
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&selected.record).unwrap(),
                );
                assert_eq!(apply.step(&service, 40_001), Step::Swapped, "{case}");
            }
        }
    }

    #[test]
    fn reader_apply_rollover_rejects_baseline_below_served_even_with_later_head() {
        let (env, authority, claim) = setup_strict_ha();
        let baseline = authority.read().unwrap().record;
        crate::server::cloud_recovery::tests::checkpoint_ha(&env, &authority, &claim, 5..=6);
        let apply = strict_attempt(&env, strict_config(&env)).unwrap();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let before = apply.progress().observation();
        // Model a stale publisher: bypass its own regression guard so the
        // reader must independently reject the lower full baseline.
        env.meta.set_raw(
            "vlite/prod/authority.json",
            &serde_json::to_vec(&baseline).unwrap(),
        );
        publish_rollover(&env, &authority, &claim);
        crate::server::cloud_recovery::tests::checkpoint_ha(&env, &authority, &claim, 7..=8);
        assert_eq!(apply.step(&service, 3_000), Step::Retry);
        assert_eq!(apply.progress().observation(), before);
        assert!(apply.progress().failure().is_none());
        assert!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(6)
                .unwrap()
                .is_some()
        );
        assert!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(8)
                .unwrap()
                .is_none()
        );
        assert_eq!(env.sets.reader_pins().unwrap()[0].0, env.set_id);
    }

    #[test]
    fn reader_apply_rollover_refusals_preserve_served_slot_and_retry() {
        for case in [
            "corrupt",
            "capacity",
            "space",
            "moved",
            "lineage",
            "regression",
        ] {
            let (env, authority, claim) = setup_strict_ha();
            let mut config = strict_config(&env);
            if case == "capacity" {
                config.capacity_bytes = std::fs::metadata(env.dir.path().join("source.vlite"))
                    .unwrap()
                    .len();
            }
            let apply = strict_attempt(&env, config).unwrap();
            let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
            let before = apply.progress().observation();
            let original_authority = authority.read().unwrap().record;
            let old = std::fs::read(slot(&env, "reader-a")).unwrap();
            let manifest = publish_rollover(&env, &authority, &claim);
            let baseline = authority.read().unwrap();
            if case == "capacity" {
                crate::server::cloud_recovery::tests::checkpoint_ha(
                    &env,
                    &authority,
                    &claim,
                    5..=6,
                );
            } else if case == "corrupt" {
                let entry = manifest
                    .manifest
                    .objects
                    .iter()
                    .find(|entry| entry.role == cloud::ROLE_DATABASE)
                    .unwrap();
                env.data.set_raw(
                    &format!(
                        "vlite/prod/sets/{}/objects/{}",
                        manifest.manifest.set_id, entry.sha256
                    ),
                    b"corrupt",
                );
            } else if case == "moved" {
                let (store, prefix) = env.sets.coordination();
                let authority = crate::server::authority::AuthorityStore::new(store, prefix);
                let sha = &manifest
                    .manifest
                    .objects
                    .iter()
                    .find(|entry| entry.role == cloud::ROLE_DATABASE)
                    .unwrap()
                    .sha256;
                env.data.hook(Op::Get, sha, move || {
                    let current = authority.read().unwrap();
                    authority
                        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                        .unwrap();
                });
            } else if case == "lineage" || case == "regression" {
                let mut record = baseline.record.clone();
                if case == "lineage" {
                    record.lineage = "f".repeat(16);
                } else {
                    record.head.as_mut().unwrap().sequence = 3;
                }
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&record).unwrap(),
                );
            }
            if case == "space" {
                cloud::FREE_BYTES.with(|free| free.set(Some(Some(0))));
            }
            let result = apply.step(&service, 3_000);
            cloud::FREE_BYTES.with(|free| free.set(None));
            assert_eq!(result, Step::Retry, "{case}");
            assert_eq!(apply.progress().observation(), before, "{case}");
            assert!(apply.progress().failure().is_none(), "{case}");
            if case == "capacity" {
                assert_eq!(std::fs::read(slot(&env, "reader-b")).unwrap(), old);
            }
            assert_eq!(
                std::fs::read(slot(&env, "reader-a")).unwrap(),
                old,
                "{case}"
            );
            assert_eq!(env.sets.reader_pins().unwrap().len(), 1, "{case}");
            assert_eq!(env.sets.reader_pins().unwrap()[0].0, env.set_id, "{case}");
            assert!(
                service
                    .database
                    .read()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .get(6)
                    .unwrap()
                    .is_none()
            );
            if case == "space" {
                assert_eq!(apply.step(&service, 4_000), Step::Swapped);
            } else if case != "moved" {
                env.meta.set_raw(
                    "vlite/prod/authority.json",
                    &serde_json::to_vec(&original_authority).unwrap(),
                );
                assert_eq!(apply.step(&service, 4_000), Step::Confirmed, "{case}");
                assert!(apply.progress().failure().is_none(), "{case}");
            }
        }
    }

    /// ITEM-019: the reset of the disposable standby after a rollover
    /// reclaims that standby's database before measuring room for a copy
    /// of the served one. The modelled volume holds the follower's two
    /// copies plus the margin but not a third copy, so a measurement taken
    /// with the standby still present would refuse on every retry. The
    /// override is read once per step, so reclaimed bytes are seen by the
    /// next step, as when a handle on the replaced copy delays reclamation.
    /// A shortage keeps the served slot, pins and confirmation, and the
    /// reset retries through a true shortage until the space is there.
    fn assert_standby_reset_reclaims_before_measuring(
        env: &Env,
        apply: &ReaderApply,
        service: &Service,
        served: &str,
        standby: &str,
    ) {
        let progress = apply.progress();
        let (served, standby) = (slot(env, served), slot(env, standby));
        let copy = std::fs::read(&served).unwrap();
        let len = |path: &Path| std::fs::metadata(path).map_or(0, |meta| meta.len());
        let reclaimable = len(&standby);
        assert!(reclaimable > 0, "the replaced or failed copy is on disk");
        let needed = copy.len() as u64 + cloud::RESTORE_SPACE_MARGIN;
        let volume = needed - 1 + len(&served) + reclaimable;
        let free = |taken: u64| volume - len(&served) - len(&standby) - taken;
        let pins = || {
            let listing = env.sets.list().unwrap();
            let records: Vec<_> = listing
                .sets
                .into_iter()
                .filter_map(|set| set.record)
                .map(|record| (record.set_id, record.pins))
                .collect();
            (records, env.sets.reader_pins().unwrap())
        };
        let held = pins();
        let before = progress.observation();
        let sequence = progress.applied().0;
        // First the standby is present; then other data takes the bytes it
        // freed, a true shortage.
        for (at, taken) in [(50_000, 0), (51_000, reclaimable)] {
            progress.set_clock_ms(at);
            cloud::FREE_BYTES.with(|cell| cell.set(Some(Some(free(taken)))));
            let step = apply.step(service, at);
            cloud::FREE_BYTES.with(|cell| cell.set(None));
            assert_eq!(step, Step::Retry, "{at}");
            assert!(!standby.exists(), "{at}: the standby was not reclaimed");
            assert!(standby.parent().unwrap().is_dir(), "{at}");
            assert_eq!(std::fs::read(&served).unwrap(), copy, "{at}");
            assert_eq!(pins(), held, "{at}");
            assert_eq!(progress.observation(), before, "{at}");
            assert!(progress.failure().is_none(), "{at}");
            let owner = service.database.read().unwrap();
            assert!(owner.as_ref().unwrap().get(sequence).unwrap().is_some());
        }
        progress.set_clock_ms(52_000);
        cloud::FREE_BYTES.with(|cell| cell.set(Some(Some(free(0)))));
        let step = apply.step(service, 52_000);
        cloud::FREE_BYTES.with(|cell| cell.set(None));
        assert_eq!(step, Step::Confirmed);
        assert_eq!(std::fs::read(&standby).unwrap(), copy);
        assert_eq!(std::fs::read(&served).unwrap(), copy);
        assert_eq!(progress.applied(), (sequence, 52_000));
        assert_eq!(pins(), held);
        assert!(progress.failure().is_none());
    }

    #[test]
    fn reader_apply_standby_reset_reclaims_the_standby_before_measuring_space() {
        use crate::server::cloud_recovery::tests::setup_ha;
        // A completed rollover serves reader-b; reader-a holds the replaced
        // baseline.
        let (env, authority, claim) = setup_ha();
        let apply = enroll_manual(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        publish_rollover(&env, &authority, &claim);
        apply.progress().set_clock_ms(3_000);
        assert_eq!(apply.step(&service, 3_000), Step::Swapped);
        assert_standby_reset_reclaims_before_measuring(
            &env, &apply, &service, "reader-b", "reader-a",
        );

        // A rollover refused after its full download keeps serving reader-a
        // and leaves its copy in reader-b once the authority names the
        // served set again.
        let (env, authority, claim) = setup_ha();
        let apply = enroll_manual(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let served = serde_json::to_vec(&authority.read().unwrap().record).unwrap();
        let manifest = publish_rollover(&env, &authority, &claim);
        let sha = &manifest
            .manifest
            .objects
            .iter()
            .find(|entry| entry.role == cloud::ROLE_DATABASE)
            .unwrap()
            .sha256;
        let meta = env.meta.clone();
        env.data.hook(Op::Get, sha, move || {
            meta.set_raw("vlite/prod/authority.json", &served);
        });
        apply.progress().set_clock_ms(3_000);
        assert_eq!(apply.step(&service, 3_000), Step::Retry);
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert_standby_reset_reclaims_before_measuring(
            &env, &apply, &service, "reader-a", "reader-b",
        );
    }

    #[test]
    fn reader_apply_step_unpublished_set_fails_and_releases_pin() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let mut record = record(&env);
        record.state = SetState::Staging;
        env.meta.set_raw(
            &format!("vlite/prod/sets/{}/record.json", env.set_id),
            &serde_json::to_vec(&record).unwrap(),
        );
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn reader_apply_step_capacity_failure_keeps_the_served_generation() {
        let env = setup();
        let mut config = config(&env);
        config.capacity_bytes = std::fs::metadata(env.dir.path().join("source.vlite"))
            .unwrap()
            .len();
        let apply = ReaderApply::enroll_with(env.sets.clone(), config, "replica", 1_000)
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let standby = slot(&env, "reader-b");
        let before = std::fs::read(&standby).unwrap();
        checkpoint(&env, puts(5..=6), None);
        env.data.hook(Op::Get, "/objects/", || {
            panic!("downloaded an oversized suffix")
        });
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(std::fs::read(standby).unwrap(), before);
        assert_eq!(
            apply.progress().failure().as_deref(),
            Some("reader_capacity_exceeded")
        );
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert!(
            service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(6)
                .unwrap()
                .is_none()
        );
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn reader_apply_ha_capacity_counts_only_unapplied_frames_before_download() {
        use crate::server::cloud_recovery::tests::checkpoint_ha;
        let (env, authority, claim) = setup_strict_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=5);
        checkpoint_ha(&env, &authority, &claim, 6..=6);
        let size = std::fs::metadata(env.dir.path().join("source.vlite"))
            .unwrap()
            .len();
        let mut exact = strict_config(&env);
        exact.capacity_bytes = size;
        let apply = strict_attempt(&env, exact).unwrap();
        assert_eq!(apply.progress().applied().0, 6);
        for name in ["reader-a", "reader-b"] {
            assert_eq!(std::fs::metadata(slot(&env, name)).unwrap().len(), size);
        }
        apply.stop();

        let mut short = strict_config(&env);
        short.capacity_bytes = size - 1;
        let archive = env.sets.open_archive_ha(&authority, &claim).unwrap();
        let first = &archive.checkpoints()[0].checkpoint;
        env.data.hook(Op::Get, &first.segment_sha256, || {
            panic!("downloaded first segment")
        });
        let error = strict_attempt(&env, short).err().unwrap();
        assert_eq!(error.code, "reader_capacity_exceeded");
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(!slot(&env, "reader-a").exists());
        assert!(!slot(&env, "reader-b").exists());
    }

    #[test]
    fn reader_apply_step_permanent_store_error_fails_and_releases_pin() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        env.meta.fault(Op::Get, "record.json", Fault::Refuse, 0, 1);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(
            apply.progress().failure().as_deref(),
            Some("cloud_store_failed")
        );
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn reader_apply_step_reseed_fails_and_releases_pin() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        let mut standby = Database::open(slot(&env, "reader-b")).unwrap();
        standby.put(5, &[0.0, 0.0, 1.0], b"not archived").unwrap();
        standby.close().unwrap();
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        assert_eq!(env.pins(), 0);
    }

    #[test]
    fn reader_apply_step_transient_store_error_retries() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(apply.step(&service, 2_000), Step::Retry);
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert!(apply.progress().failure().is_none());
        checkpoint(&env, puts(5..=6), None);
        cloud::FREE_BYTES.with(|free| free.set(Some(Some(0))));
        let step = apply.step(&service, 3_000);
        cloud::FREE_BYTES.with(|free| free.set(None));
        assert_eq!(step, Step::Retry);
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert_eq!(env.pins(), 1);
    }

    #[test]
    fn reader_apply_step_after_failure_makes_no_store_call() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        apply.progress().fail("stop".into());
        let called = Arc::new(AtomicBool::new(false));
        let count = called.clone();
        env.meta.hook(Op::List, "", move || {
            count.store(true, Ordering::SeqCst);
        });
        assert_eq!(apply.step(&service, 2_000), Step::Stopped);
        assert!(!called.load(Ordering::SeqCst));
    }

    #[test]
    fn reader_apply_stop_releases_pin() {
        let env = setup();
        let mut apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        apply.start(service);
        apply.stop();
        assert_eq!(env.pins(), 0);
    }

    #[tokio::test]
    async fn reader_apply_failed_reader_is_not_ready() {
        let env = setup();
        let apply = enroll(&env);
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        extra_set(&env, true, SetState::Published);
        assert_eq!(apply.step(&service, 2_000), Step::Failed);
        let response = router(service)
            .oneshot(
                Request::builder()
                    .uri("/ready")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("reader_apply_failed"));
    }

    /// A reader of `env` enrolled at wall and manual-clock time 1_000 ms.
    fn enroll_manual(env: &Env) -> ReaderApply {
        ReaderApply::enroll_clocked(
            env.sets.clone(),
            config(env),
            "replica",
            1_000,
            Progress::manual_clock(1_000),
        )
        .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message))
    }

    #[test]
    fn freshness_ages_on_the_local_clock_and_wall_time_never_rejuvenates() {
        let env = setup();
        let apply = enroll_manual(&env);
        let progress = apply.progress();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        progress.set_clock_ms(31_000);
        assert!(!service.reader_stale(0));
        progress.set_clock_ms(31_001);
        // A wall clock stepped back to (or before) the confirmation, or
        // forward, is not consulted: the local elapsed time decides.
        for wall in [0, 500, 1_000, 31_001, u64::MAX] {
            assert!(service.reader_stale(wall), "{wall}");
        }
        // A retried step confirms nothing and renews nothing.
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(apply.step(&service, 500), Step::Retry);
        assert!(service.reader_stale(500));
        // A successful authoritative read renews from its own start, even
        // under a wall clock that went backwards (kept for diagnostics).
        assert_eq!(apply.step(&service, 500), Step::Confirmed);
        assert_eq!(progress.applied(), (4, 500));
        assert!(!service.reader_stale(0));
        progress.set_clock_ms(61_001);
        assert!(!service.reader_stale(0));
        progress.set_clock_ms(61_002);
        assert!(service.reader_stale(0));
    }

    #[test]
    fn slow_source_reads_and_apply_consume_the_bound() {
        let env = setup();
        let apply = enroll_manual(&env);
        let progress = apply.progress();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        checkpoint(&env, puts(5..=6), None);
        progress.set_clock_ms(10_000);
        // The archive data read takes 30 001 ms of local time.
        let slow = progress.clone();
        env.data
            .hook(Op::Get, "", move || slow.set_clock_ms(40_001));
        assert_eq!(apply.step(&service, 10_000), Step::Swapped);
        assert_eq!(progress.applied(), (6, 10_000));
        // Anchored at the step's start, before the authoritative read.
        assert!(service.reader_stale(10_000));
        progress.set_clock_ms(9_999);
        assert!(service.reader_stale(10_000), "a regressed clock is refused");
    }

    #[test]
    fn slow_enrollment_reads_consume_the_bound() {
        let env = setup();
        let clock = Progress::manual_clock(1_000);
        let slow = clock.clone();
        env.data.hook(Op::Get, "", move || {
            slow.set(std::time::Duration::from_millis(31_001));
        });
        let apply =
            ReaderApply::enroll_clocked(env.sets.clone(), config(&env), "replica", 1_000, clock)
                .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert_eq!(apply.progress().applied(), (4, 1_000));
        assert!(service.reader_stale(1_000));
    }

    #[test]
    fn recovery_retries_and_failures_keep_the_earlier_confirmation() {
        use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
        let (env, authority, claim) = setup_ha();
        checkpoint_ha(&env, &authority, &claim, 5..=6);
        let apply = enroll_manual(&env);
        let progress = apply.progress();
        let service = reader(&slot(&env, "reader-a")).with_reader_apply(&apply);
        assert_eq!(progress.epoch(), Some(claim.epoch));
        // An unavailable authority read renews nothing.
        progress.set_clock_ms(10_000);
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, 0, 1);
        assert_eq!(apply.step(&service, 10_000), Step::Retry);
        // Under a recovering (non-serving) authority the frozen base is
        // followed and served, but neither a no-op confirmation nor an
        // applied base renews the earlier confirmation.
        checkpoint_ha(&env, &authority, &claim, 7..=8);
        let current = authority.read().unwrap();
        let recovering = authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        progress.set_clock_ms(20_000);
        assert_eq!(apply.step(&service, 20_000), Step::Swapped);
        assert_eq!(progress.applied(), (8, 1_000));
        assert_eq!(progress.epoch(), Some(claim.epoch));
        assert!(recovering.record.epoch > claim.epoch);
        progress.set_clock_ms(25_000);
        assert_eq!(apply.step(&service, 25_000), Step::Confirmed);
        assert_eq!(progress.applied(), (8, 1_000));
        progress.set_clock_ms(31_000);
        assert!(!service.reader_stale(25_000));
        progress.set_clock_ms(31_001);
        assert!(service.reader_stale(25_000));
        // A failed step renews nothing either, and the failure latches.
        env.meta.remove("vlite/prod/authority.json");
        assert_eq!(apply.step(&service, 40_000), Step::Failed);
        assert_eq!(progress.applied(), (8, 1_000));
        assert!(service.reader_stale(40_000));
    }

    fn file(dir: &Path, name: &str, ids: std::ops::RangeInclusive<u64>) -> std::path::PathBuf {
        let path = dir.join(name);
        let mut db = Database::create(&path, 1).unwrap();
        for id in ids {
            db.put(id, &[id as f32], b"").unwrap();
        }
        db.close().unwrap();
        path
    }

    fn advance(path: &Path, ids: std::ops::RangeInclusive<u64>) {
        let mut db = Database::open(path).unwrap();
        for id in ids {
            db.put(id, &[id as f32], b"").unwrap();
        }
        db.close().unwrap();
    }

    fn reader(path: &Path) -> Service {
        Service::new(Database::open_read_only(path).unwrap())
            .with_serve_mode(ServeMode::Reader)
            .unwrap()
    }

    async fn status(service: &Service, uri: &str) -> StatusCode {
        router(service.clone())
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn a_swapped_generation_serves_the_advanced_copy_and_frees_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let served = file(dir.path(), "a.vlite", 1..=2);
        let advanced = dir.path().join("b.vlite");
        std::fs::copy(&served, &advanced).unwrap();
        advance(&advanced, 3..=4);
        let service = reader(&served);
        assert_eq!(
            status(&service, "/v1/vectors/4").await,
            StatusCode::NOT_FOUND
        );

        service
            .swap_reader_generation(Database::open_read_only(&advanced).unwrap())
            .unwrap();

        assert_eq!(status(&service, "/v1/vectors/4").await, StatusCode::OK);
        assert_eq!(status(&service, "/ready").await, StatusCode::OK);
        // The retired generation released its shared lock: the file can be
        // advanced again while the new one is served.
        advance(&served, 3..=5);
        assert!(matches!(
            Database::open(&advanced),
            Err(crate::Error::Locked)
        ));
    }

    /// GATE-004 (TEST-006): a request dispatched under the predecessor's
    /// confirmation that reaches the owner lock only after a rollover swap
    /// reads the successor, so it is stamped with the confirmation the swap
    /// published, never the predecessor's sequence, epoch or age; an epoch
    /// change at an equal sequence counts too.
    #[tokio::test]
    async fn a_read_waiting_on_a_rollover_is_stamped_with_the_generation_it_read() {
        use std::sync::mpsc;

        use axum::body::to_bytes;
        use serde_json::{Value, json};

        let (mut seen, mut want) = (Vec::new(), Vec::new());
        for (sequence, epoch, method, uri, body) in [
            (9, 6, "GET", "/v1/vectors/4", ""),
            (9, 6, "POST", "/v1/search", r#"{"vector":[4.0],"k":1}"#),
            (9, 6, "GET", "/ready", ""),
            (9, 6, "GET", "/v1/admin/serve-status", ""),
            (7, 6, "GET", "/v1/vectors/1", ""),
        ] {
            let case = format!("{method} {uri} -> {sequence}/{epoch}");
            let dir = tempfile::tempdir().unwrap();
            let served = file(dir.path(), "a.vlite", 1..=2);
            let successor = dir.path().join("b.vlite");
            std::fs::copy(&served, &successor).unwrap();
            if sequence > 7 {
                advance(&successor, 3..=4);
            }
            let progress = Arc::new(Progress::manual(1_000));
            let mut service = reader(&served);
            service.reader = Some(progress.clone());
            assert!(progress.publish(7, Some(5), progress.sample().unwrap(), 0));

            // A rollover that holds the owner lock until released and
            // publishes the successor's confirmation under it.
            let (entered_tx, entered) = mpsc::channel();
            let (release, released) = mpsc::channel::<()>();
            let swapper = {
                let service = service.clone();
                let progress = progress.clone();
                let next = Database::open_read_only(&successor).unwrap();
                std::thread::spawn(move || {
                    service.swap_reader_generation_with(next, || {
                        entered_tx.send(()).unwrap();
                        released.recv().unwrap();
                        progress.set_clock_ms(2_000);
                        let anchor = progress.sample().unwrap();
                        assert!(progress.publish(sequence, Some(epoch), anchor, 0));
                    })
                })
            };
            tokio::task::spawn_blocking(move || entered.recv().unwrap())
                .await
                .unwrap();
            let idle = service.workers.available_permits();
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let pending = tokio::spawn(router(service.clone()).oneshot(request));
            // Dispatched under the predecessor's confirmation and admitted
            // to a worker, which waits for the owner lock.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while service.workers.available_permits() == idle {
                assert!(
                    !pending.is_finished() && std::time::Instant::now() < deadline,
                    "{case}"
                );
                tokio::task::yield_now().await;
            }
            assert_eq!(progress.applied().0, 7, "{case}");
            release.send(()).unwrap();
            tokio::task::spawn_blocking(move || swapper.join().unwrap())
                .await
                .unwrap()
                .unwrap();

            let response = pending.await.unwrap().unwrap();
            let status = response.status();
            let stamp = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .map(|value| value.to_str().unwrap().to_owned())
            };
            let stamped = (
                stamp("x-vlite-applied-sequence"),
                stamp("x-vlite-epoch"),
                stamp("x-vlite-applied-age-ms"),
            );
            let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let json: Value = serde_json::from_slice(&bytes).unwrap();
            // What the body shows was read alongside the stamp.
            let (read, expected) = match uri {
                "/v1/search" => (json["hits"][0]["id"].clone(), json!("4")),
                "/v1/admin/serve-status" => (
                    json!([json["reader"]["applied_sequence"], json["reader"]["age_ms"]]),
                    json!([sequence, 0]),
                ),
                _ => (Value::Null, Value::Null),
            };
            seen.push((case.clone(), status, stamped, read));
            want.push((
                case,
                StatusCode::OK,
                (
                    Some(sequence.to_string()),
                    Some(epoch.to_string()),
                    Some("0".to_owned()),
                ),
                expected,
            ));
        }
        assert_eq!(seen, want);
    }

    #[tokio::test]
    async fn a_swap_is_refused_for_another_family_or_a_writable_side() {
        let dir = tempfile::tempdir().unwrap();
        let served = file(dir.path(), "a.vlite", 1..=2);
        let other = file(dir.path(), "other.vlite", 1..=4);
        let service = reader(&served);

        let error = service
            .swap_reader_generation(Database::open_read_only(&other).unwrap())
            .unwrap_err();
        assert!(error.to_string().contains("another lineage"), "{error}");
        // The refused handle was closed and the served one kept.
        Database::open(&other).unwrap().close().unwrap();
        assert_eq!(status(&service, "/v1/vectors/2").await, StatusCode::OK);
        assert_eq!(
            status(&service, "/v1/vectors/4").await,
            StatusCode::NOT_FOUND
        );

        let copy = dir.path().join("b.vlite");
        std::fs::copy(&served, &copy).unwrap();
        let error = service
            .swap_reader_generation(Database::open(&copy).unwrap())
            .unwrap_err();
        assert!(error.to_string().contains("not read-only"), "{error}");
        Database::open(&copy).unwrap().close().unwrap();

        let writable = file(dir.path(), "writer.vlite", 1..=2);
        let twin = dir.path().join("twin.vlite");
        std::fs::copy(&writable, &twin).unwrap();
        let service = Service::new(Database::open(&writable).unwrap());
        let error = service
            .swap_reader_generation(Database::open_read_only(&twin).unwrap())
            .unwrap_err();
        assert!(error.to_string().contains("writable"), "{error}");
        Database::open(&twin).unwrap().close().unwrap();
    }

    #[tokio::test]
    async fn a_failed_reader_is_not_ready_and_keeps_its_first_reason() {
        let dir = tempfile::tempdir().unwrap();
        let served = file(dir.path(), "a.vlite", 1..=2);
        let progress = Arc::new(Progress::default());
        let mut service = reader(&served);
        service.reader = Some(progress.clone());
        assert_eq!(status(&service, "/ready").await, StatusCode::OK);

        progress.fail("a newer published set".into());
        progress.fail("later".into());

        assert_eq!(
            status(&service, "/ready").await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(progress.failure().as_deref(), Some("a newer published set"));
        // Reads keep serving the last verified generation.
        assert_eq!(status(&service, "/v1/vectors/2").await, StatusCode::OK);
    }

    #[test]
    fn progress_reports_the_confirmed_position() {
        let progress = Progress::manual(1_000);
        assert_eq!(progress.applied(), (0, 0));
        assert!(progress.publish(7, Some(3), progress.sample().unwrap(), 1_000));
        assert_eq!(progress.applied(), (7, 1_000));
        assert_eq!(progress.epoch(), Some(3));
        // Recovery records what is served but keeps anchor and wall time.
        progress.set_clock_ms(5_000);
        assert!(progress.hold(8, Some(2)));
        assert_eq!(progress.applied(), (8, 1_000));
        let observed = progress.freshness(progress.observation());
        assert_eq!((observed.sequence, observed.epoch), (8, Some(2)));
        assert_eq!(observed.age_ms, Some(4_000));
        assert!(!Progress::manual(1_000).hold(8, None));
    }

    #[test]
    fn age_is_unknown_until_confirmed_and_a_regressing_clock_is_refused() {
        use std::time::Duration;
        let progress = Progress::manual(1_000);
        assert_eq!(progress.bound(), 0);
        let none = progress.freshness(progress.observation());
        assert_eq!((none.sequence, none.epoch, none.age_ms), (0, None, None));
        assert!(!none.stale, "no bound, never stale");
        progress.set_bound(30_000);
        assert!(progress.freshness(None).stale, "bounded and unconfirmed");
        // An anchor ahead of the clock is refused.
        assert!(!progress.publish(3, None, Duration::from_millis(1_001), 1));
        assert!(progress.publish(3, None, progress.sample().unwrap(), 1));
        progress.set_clock_ms(5_000);
        assert_eq!(progress.bound(), 30_000);
        assert_eq!(
            progress.freshness(progress.observation()).age_ms,
            Some(4_000)
        );
        // An older anchor never replaces a newer one.
        assert!(!progress.publish(4, None, Duration::from_millis(999), 2));
        assert_eq!(progress.applied(), (3, 1));
        // A clock below the anchor has no age and is stale.
        progress.set_clock_ms(500);
        let regressed = progress.freshness(progress.observation());
        assert_eq!(regressed.age_ms, None);
        assert!(regressed.stale);
        // A system progress ages on the local freshness clock.
        let system = Progress::default();
        assert!(system.publish(1, None, system.sample().unwrap(), 0));
        assert!(system.freshness(system.observation()).age_ms.is_some());
    }

    /// ITEM-020 (OD-005, C-06/C-07): on Linux a system progress samples the
    /// kernel's `CLOCK_BOOTTIME`, which keeps counting through a system
    /// suspend the kernel reports, so such a suspend ages a confirmation.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_system_progress_samples_boottime() {
        use crate::server::freshness_clock::kernel_boottime;
        let progress = Progress::default();
        let before = kernel_boottime();
        let sample = progress.sample().unwrap();
        let after = kernel_boottime();
        assert!(
            before <= sample && sample <= after,
            "{before:?} <= {sample:?} <= {after:?}"
        );
    }

    /// ITEM-020: a suspend the kernel reports ages a confirmation as running
    /// time does; the bound stays inclusive.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reported_suspend_ages_a_confirmation_past_its_bound() {
        use crate::server::freshness_clock::fake;
        fake::boot();
        let progress = Progress::with_clock(super::Clock::System(fake::now));
        progress.set_bound(30_000);
        assert!(progress.publish(3, Some(2), progress.sample().unwrap(), 1));
        fake::run(1_000);
        fake::suspend(29_000);
        let at_bound = progress.freshness(progress.observation());
        assert_eq!((at_bound.age_ms, at_bound.stale), (Some(30_000), false));
        fake::suspend(1);
        let past = progress.freshness(progress.observation());
        assert_eq!((past.age_ms, past.stale), (Some(30_001), true));
    }

    /// ITEM-020: an unreadable clock samples no anchor, publishes nothing
    /// and ages a confirmation to unknown, which is stale under a bound.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_clock_fails_closed() {
        use crate::server::freshness_clock::fake;
        fake::boot();
        let progress = Progress::with_clock(super::Clock::System(fake::now));
        progress.set_bound(30_000);
        let anchor = progress.sample().unwrap();
        assert!(progress.publish(3, Some(2), anchor, 1));
        fake::break_clock();
        assert_eq!(progress.sample(), None);
        assert!(!progress.publish(4, Some(2), anchor, 2));
        assert_eq!(progress.applied(), (3, 1));
        let unknown = progress.freshness(progress.observation());
        assert_eq!((unknown.age_ms, unknown.stale), (None, true));
    }
}
