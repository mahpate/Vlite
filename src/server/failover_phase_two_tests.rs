use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef},
    cloud_backup::{
        ObjectStore,
        fake::{Fault, Memory, Op},
    },
    failover::{
        self,
        api::{Intent, Mode},
    },
    failover_proof::tests::stopped_fixture,
    tenant_provisioning::guard::Guards,
};

const OWNER: &str = "attempt-a";
const NOW: u64 = 1_000_000;

#[path = "failover_lifecycle_tests.rs"]
mod lifecycle_tests;

#[derive(Clone, Copy, Default)]
enum Omit {
    #[default]
    Nothing,
    Exclusion,
    PriorInventory,
    Stopped,
    PriorPending,
    PriorUnknown,
    PriorForeignResource,
    PriorUninventoriedRevision,
    UnexcludedMutator,
    ForeignBinding,
    ForeignReservation,
    SharedTarget,
    StaleStop,
}

/// No credentials, transport, ARM mutations or production permission source.
struct RecordingAdapter {
    memory: Arc<Memory>,
    target: TargetBinding,
    reservation: Reservation,
    dispatches: Arc<AtomicUsize>,
    omit: Omit,
    safety_reads: usize,
    lose_proof_at: Option<usize>,
    /// `(now_ms, max_age_ms)` replacing the default `(NOW, 1_000)`.
    clock: Option<(u64, u64)>,
    /// A read the fake store cannot produce (an empty ETag, or the expected
    /// ETag with other content), returned by `authority` instead of reading.
    authority_override: Option<Snapshot>,
}

impl RecordingAdapter {
    fn store(&self) -> AuthorityStore {
        AuthorityStore::new(self.memory.clone(), self.target.authority_prefix.clone())
    }

    fn check_target(&self, target: &TargetBinding) -> Result<(), Error> {
        if *target == self.target {
            Ok(())
        } else {
            Err(Error::Binding)
        }
    }
}

impl OfflineAdapter for RecordingAdapter {
    fn reservation(
        &mut self,
        operation: &OperationIntent,
        owner: &str,
    ) -> Result<Reservation, Error> {
        if operation.operation_id != self.reservation.operation_id
            || owner != self.reservation.owner
        {
            return Err(Error::Ownership);
        }
        Ok(self.reservation.clone())
    }

    fn safety(&mut self, _: &Reservation) -> Result<Safety, Error> {
        self.safety_reads += 1;
        if self.lose_proof_at == Some(self.safety_reads) {
            return Err(Error::MissingProof);
        }
        let mutators = BTreeSet::from(["old-worker".to_string(), "operator".to_string()]);
        let mut safety = Safety {
            binding: self.target.clone(),
            reservation: self.reservation.clone(),
            target_tenants: vec![self.reservation.tenant.clone()],
            mutators: mutators.clone(),
            no_new_mutations: Some(NoNewMutations {
                reservation: self.reservation.clone(),
                excluded_mutators: mutators,
                platform: PlatformExclusion::RecordedNonReactivation,
                evidence_digest: "a".repeat(64),
            }),
            prior_operations: Some(PriorOperations {
                reservation: self.reservation.clone(),
                inventory_digest: "b".repeat(64),
                admissions: vec![
                    PriorAdmission {
                        resource_id: self.target.app_resource_id.clone(),
                        operation_id: "exact-old-update-operation".into(),
                        request_digest: "c".repeat(64),
                        outcome: PriorOutcome::RecordedTerminalWithoutDelayedEffects {
                            evidence_digest: "d".repeat(64),
                        },
                    },
                    PriorAdmission {
                        resource_id: format!(
                            "{}/revisions/writer--one",
                            self.target.app_resource_id
                        ),
                        operation_id: "exact-old-revision-deactivation".into(),
                        request_digest: "e".repeat(64),
                        outcome: PriorOutcome::RecordedTerminalWithoutDelayedEffects {
                            evidence_digest: "f".repeat(64),
                        },
                    },
                ],
            }),
            stopped: Some(stopped_fixture(
                &self.target,
                self.reservation.generation,
                NOW,
            )),
            now_ms: NOW,
            max_age_ms: 1_000,
        };
        if let Some((now_ms, max_age_ms)) = self.clock {
            safety.now_ms = now_ms;
            safety.max_age_ms = max_age_ms;
        }
        match self.omit {
            Omit::Nothing => {}
            Omit::Exclusion => safety.no_new_mutations = None,
            Omit::PriorInventory => safety.prior_operations = None,
            Omit::Stopped => safety.stopped = None,
            Omit::PriorPending => {
                safety.prior_operations.as_mut().unwrap().admissions[0].outcome =
                    PriorOutcome::Pending
            }
            Omit::PriorUnknown => {
                safety.prior_operations.as_mut().unwrap().admissions[0].outcome =
                    PriorOutcome::Unknown
            }
            Omit::PriorForeignResource => safety.prior_operations.as_mut().unwrap().admissions[0]
                .resource_id
                .push_str("-other"),
            Omit::PriorUninventoriedRevision => {
                safety.prior_operations.as_mut().unwrap().admissions[1]
                    .resource_id
                    .push_str("-other")
            }
            Omit::UnexcludedMutator => {
                safety.mutators.insert("portal-admin".into());
            }
            Omit::ForeignBinding => safety.binding.authority_store_id.push_str("-other"),
            Omit::ForeignReservation => safety.reservation.owner.push_str("-other"),
            Omit::SharedTarget => safety.target_tenants.push("tenant-b".into()),
            Omit::StaleStop => safety.now_ms += 10_000,
        }
        Ok(safety)
    }

    fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error> {
        self.check_target(target)?;
        if let Some(snapshot) = &self.authority_override {
            return Ok(snapshot.clone());
        }
        self.store()
            .read()
            .map(Into::into)
            .map_err(|_| Error::Indeterminate)
    }

    fn check_guard(&mut self, target: &TargetBinding, _: bool) -> Result<(), Error> {
        self.check_target(target)?;
        Guards::of(&self.store())
            .check_transfer()
            .map_err(|_| Error::MissingProof)
    }

    /// A target outside any lifecycle: no owner to check.
    fn check_owner(&mut self, _: &Reservation, _: bool) -> Result<(), Error> {
        Ok(())
    }

    fn retire_authority(&mut self, target: &TargetBinding) -> Result<(), Error> {
        self.check_target(target)?;
        match self.store().barrier() {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(Error::MissingProof),
            Err(_) => Err(Error::Indeterminate),
        }
    }

    fn compare_exchange(
        &mut self,
        target: &TargetBinding,
        expected: &Snapshot,
        candidate: &Record,
    ) -> Result<(), Error> {
        self.check_target(target)?;
        self.dispatches.fetch_add(1, Ordering::SeqCst);
        let name = format!("{}authority.json", target.authority_prefix);
        let bytes = serde_json::to_vec(candidate).unwrap();
        self.memory
            .put(&name, &bytes, Cond::Match(&expected.etag))
            .map(drop)
            .map_err(|error| match error {
                StoreError::Conflict => Error::Conflict,
                _ => Error::Indeterminate,
            })
    }
}

struct World {
    memory: Arc<Memory>,
    accepted: AcceptedOperation,
    journal: OperationJournal,
    dispatches: Arc<AtomicUsize>,
    initial: Record,
}

impl World {
    fn new() -> Self {
        let memory = Arc::new(Memory::default());
        let journal = OperationJournal::new(memory.clone(), "control/").unwrap();
        let intent = Intent {
            target: TargetBinding {
                target_id: "dedicated".into(),
                app_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer".into(),
                environment_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env".into(),
                installation_id: "installation".into(),
                scope_id: "scope".into(),
                lineage: "0123456789abcdef".into(),
                authority_store_id: "store".into(),
                authority_prefix: "authority/".into(),
                route_receipt_digest: "a".repeat(64),
                lifecycle_generation: 7u64.into(),
            },
            reason: "offline control-host recovery exercise".into(),
            mode: Mode::Unplanned,
            diagnostics: None,
        };
        let initial = Record {
            schema: "vlite.writer-authority/1".into(),
            installation_id: "installation".into(),
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
            writer_id: Some("a".repeat(32)),
            epoch: 1,
            revision: "b".repeat(32),
            phase: Phase::Serving,
            base: None,
            head: Some(HeadRef {
                epoch: 1,
                set_id: "20261118T000000Z-0123456789abcdef".into(),
                manifest_sha256: "c".repeat(64),
                index_sha256: Some("d".repeat(64)),
                sequence: 10,
                chain_sha256: "e".repeat(64),
            }),
            claimed_unix_ms: Some(42),
            binding: None,
            writer_profile: None,
            maintenance: None,
            planned: None,
        };
        initial.validate().unwrap();
        memory.set_raw(
            "authority/authority.json",
            &serde_json::to_vec(&initial).unwrap(),
        );
        let accepted = journal.accept("operator", "key", &intent).unwrap();
        Self {
            memory,
            accepted,
            journal,
            dispatches: Arc::default(),
            initial,
        }
    }

    fn adapter(&self) -> RecordingAdapter {
        RecordingAdapter {
            memory: self.memory.clone(),
            target: self.accepted.intent.intent.target.clone(),
            reservation: Reservation {
                operation_id: self.accepted.intent.operation_id.clone(),
                owner: OWNER.into(),
                tenant: "tenant-a".into(),
                generation: 8,
                target: self.accepted.intent.intent.target.clone(),
            },
            dispatches: self.dispatches.clone(),
            omit: Omit::Nothing,
            safety_reads: 0,
            lose_proof_at: None,
            clock: None,
            authority_override: None,
        }
    }

    fn driver(&self) -> Driver<'_, RecordingAdapter> {
        Driver::recording(&self.journal, self.adapter())
    }

    fn id(&self) -> &str {
        &self.accepted.intent.operation_id
    }

    fn status(&self) -> Status {
        self.journal.status(self.id()).unwrap().unwrap().status
    }

    fn ready(&self) -> Status {
        let mut driver = self.driver();
        let reserved = driver.reserve(&self.accepted, OWNER).unwrap();
        assert_eq!(reserved.operation_generation.0, 2);
        driver.publish_report(self.id(), OWNER, 2).unwrap()
    }

    fn pending(&self) -> Status {
        let ready = self.ready();
        let mut driver = self.driver();
        let acknowledged = driver
            .acknowledge(self.id(), OWNER, acknowledgement(&ready))
            .unwrap();
        driver
            .prepare(self.id(), OWNER, acknowledged.operation_generation.0)
            .unwrap()
    }

    fn count(&self) -> usize {
        self.dispatches.load(Ordering::SeqCst)
    }
}

fn acknowledgement(status: &Status) -> Acknowledgement {
    let report = status.report.as_ref().unwrap();
    Acknowledgement {
        actor: "operator".into(),
        report_id: report.report_id.clone(),
        expected_epoch: report.epoch,
        expected_revision: report.revision.clone(),
        report_generation: status.report_generation,
        operation_generation: status.operation_generation,
        lifecycle_generation: status.lifecycle_generation,
    }
}

#[test]
fn phase_two_journal_round_trip_preserves_cli_report_and_exact_transfer() {
    let world = World::new();
    let pending = world.pending();
    assert_eq!(pending.operation_generation.0, 5);
    assert_eq!(pending.phase, OperationPhase::TransferPending);
    assert_eq!(
        pending.report.as_ref().unwrap().loss,
        failover::api::Loss::Unknown
    );
    let before = world.driver().load(world.id()).unwrap();
    let candidate = before.record.execution.unwrap().candidate.unwrap();
    let done = world.driver().dispatch(world.id(), OWNER, 5).unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    assert!(!done.indeterminate);
    assert_eq!(candidate.epoch, 2);
    assert_eq!(candidate.phase, Phase::Recovering);
    assert!(candidate.writer_id.is_none());
    assert_eq!(candidate.base, world.initial.head);
    assert!(candidate.head.is_none());
    assert_eq!(world.count(), 1);
    assert_eq!(world.driver().reconcile(world.id(), OWNER).unwrap(), done);
    assert_eq!(
        world
            .journal
            .accept("operator", "key", &world.accepted.intent.intent)
            .unwrap()
            .status,
        done
    );
    assert_eq!(world.count(), 1);
}

/// DD-009 CR-S5-1: phase two's T keeps the writer profile, because
/// `candidate()` clones the observed record: the transfer cannot turn a
/// managed target into a legacy one. Its receipt names the profile; a
/// legacy receipt has no profile key, as before profiles.
#[test]
fn phase_two_transfer_keeps_the_writer_profile() {
    for profile in [
        None,
        Some(crate::server::authority::WriterProfile::DisposableV1),
    ] {
        let mut world = World::new();
        world.initial.writer_profile = profile;
        world.memory.set_raw(
            "authority/authority.json",
            &serde_json::to_vec(&world.initial).unwrap(),
        );
        world.pending();
        let before = world.driver().load(world.id()).unwrap();
        let candidate = before.record.execution.unwrap().candidate.unwrap();
        assert_eq!(candidate.writer_profile, profile);
        let done = world.driver().dispatch(world.id(), OWNER, 5).unwrap();
        assert_eq!(done.phase, OperationPhase::TransferPrepared);
        let landed = AuthorityStore::new(world.memory.clone(), "authority/".into())
            .read()
            .unwrap()
            .record;
        assert_eq!((landed.epoch, landed.writer_profile), (2, profile));
        let Some(TerminalOutcome::TransferPrepared { record, .. }) = &done.terminal else {
            panic!("{done:?}");
        };
        assert_eq!(
            record.writer_profile, profile,
            "the receipt names the profile"
        );
        assert_eq!(
            serde_json::to_value(record)
                .unwrap()
                .get("writer_profile")
                .cloned(),
            profile.map(|_| serde_json::json!("disposable-v1")),
            "{profile:?}"
        );
    }
}

#[test]
fn phase_two_requires_each_independent_proof_before_report_or_dispatch() {
    for omit in [
        Omit::Exclusion,
        Omit::PriorInventory,
        Omit::Stopped,
        Omit::PriorPending,
        Omit::PriorUnknown,
        Omit::PriorForeignResource,
        Omit::PriorUninventoriedRevision,
        Omit::UnexcludedMutator,
        Omit::ForeignBinding,
        Omit::ForeignReservation,
        Omit::SharedTarget,
        Omit::StaleStop,
    ] {
        let world = World::new();
        world.driver().reserve(&world.accepted, OWNER).unwrap();
        let mut driver = world.driver();
        driver.adapter.omit = omit;
        assert!(driver.publish_report(world.id(), OWNER, 2).is_err());
        assert_eq!(world.status().phase, OperationPhase::Reserved);
        assert_eq!(world.count(), 0);

        let world = World::new();
        world.pending();
        let mut driver = world.driver();
        driver.adapter.omit = omit;
        assert!(driver.dispatch(world.id(), OWNER, 5).is_err());
        assert_eq!(world.status().phase, OperationPhase::TransferPending);
        assert_eq!(world.count(), 0);
    }
}

/// OD-002 option A item 4: the clock only narrows. No `(now, max_age)`
/// stands in for a missing exclusion, prior-operation or stop proof, and a
/// stop read outside its window refuses even with every other proof present.
#[test]
fn phase_two_wall_clock_never_substitutes_for_exclusion_proof() {
    let refuse = |omit: Omit, clock: (u64, u64)| {
        let world = World::new();
        world.pending();
        let mut driver = world.driver();
        driver.adapter.omit = omit;
        driver.adapter.clock = Some(clock);
        assert_eq!(
            driver.dispatch(world.id(), OWNER, 5),
            Err(Error::MissingProof)
        );
        assert_eq!(world.status().phase, OperationPhase::TransferPending);
        assert_eq!(world.count(), 0);
    };
    for omit in [Omit::Exclusion, Omit::PriorInventory, Omit::Stopped] {
        for clock in [
            (0, 1_000),
            (NOW, 1_000),
            (NOW, u64::MAX),
            (NOW + 1_000, 1_000),
            (u64::MAX, 1_000),
            (u64::MAX, u64::MAX),
        ] {
            refuse(omit, clock);
        }
    }
    for clock in [
        (0, 1_000),
        (NOW - 200, 1_000),
        (NOW + 1_000, 1_000),
        (u64::MAX, 1_000),
    ] {
        refuse(Omit::Nothing, clock);
    }
    let world = World::new();
    world.pending();
    let mut driver = world.driver();
    driver.adapter.clock = Some((NOW, 1_000));
    assert_eq!(
        driver.dispatch(world.id(), OWNER, 5).unwrap().phase,
        OperationPhase::TransferPrepared
    );
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_rechecks_proofs_after_uncertainty_is_journaled() {
    let world = World::new();
    world.pending();
    let mut driver = world.driver();
    driver.adapter.lose_proof_at = Some(2);
    assert_eq!(
        driver.dispatch(world.id(), OWNER, 5),
        Err(Error::MissingProof)
    );
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert!(world.status().indeterminate);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 6),
        Err(Error::Indeterminate)
    );
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_unknown_authority_outcomes_only_reconcile_the_exact_candidate() {
    for (fault, applied) in [
        (Fault::Before, false),
        (Fault::After, true),
        (Fault::Refuse, false),
    ] {
        let world = World::new();
        world.pending();
        world.memory.fault(Op::Put, "authority.json", fault, 0, 1);
        let result = world.driver().dispatch(world.id(), OWNER, 5);
        if applied {
            assert_eq!(result.unwrap().phase, OperationPhase::TransferPrepared);
        } else {
            assert_eq!(result, Err(Error::Indeterminate));
            for _ in 0..3 {
                assert_eq!(
                    world.driver().reconcile(world.id(), OWNER),
                    Err(Error::Indeterminate)
                );
                assert!(world.driver().dispatch(world.id(), OWNER, 6).is_err());
            }
            assert!(world.status().terminal.is_none());
        }
        assert_eq!(world.count(), 1);
    }
}

#[test]
fn phase_two_unknown_dispatch_journal_ack_never_grants_a_ticket() {
    for fault in [Fault::Before, Fault::After] {
        let world = World::new();
        world.pending();
        world
            .memory
            .fault(Op::Put, "failover-operations", fault, 0, 1);
        assert_eq!(
            world.driver().dispatch(world.id(), OWNER, 5),
            Err(Error::Indeterminate)
        );
        assert_eq!(world.count(), 0);
        if matches!(fault, Fault::After) {
            assert_eq!(world.status().phase, OperationPhase::Reconciling);
            assert_eq!(
                world.driver().reconcile(world.id(), OWNER),
                Err(Error::Indeterminate)
            );
        } else {
            assert_eq!(world.status().phase, OperationPhase::TransferPending);
        }
    }
}

#[test]
fn phase_two_restart_cannot_repeat_an_admitted_transfer_or_take_over() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(
        world.driver().reconcile(world.id(), "new-host"),
        Err(Error::Ownership)
    );
    assert!(world.driver().reserve(&world.accepted, "new-host").is_err());
    assert!(world.driver().publish_report(world.id(), OWNER, 6).is_err());
    assert!(
        world
            .journal
            .cancel_accepted(world.id(), "operator", 1)
            .is_err()
    );
    assert!(world.driver().dispatch(world.id(), OWNER, 6).is_err());
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_uncertain_journal_readback_keeps_dispatch_closed() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "failover-operations", Fault::After, 0, 1);
    world
        .memory
        .fault(Op::Get, "failover-operations", Fault::Before, 1, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.count(), 0);
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
}

#[test]
fn phase_two_concurrent_dispatch_has_one_cas_winner() {
    let world = World::new();
    world.pending();
    let memory = world.memory.clone();
    let adapter = world.adapter();
    let id = world.id().to_owned();
    world.memory.hook(Op::Put, "failover-operations", move || {
        let journal = OperationJournal::new(memory, "control/").unwrap();
        let done = Driver::recording(&journal, adapter)
            .dispatch(&id, OWNER, 5)
            .unwrap();
        assert_eq!(done.phase, OperationPhase::TransferPrepared);
    });
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Conflict)
    );
    assert_eq!(world.status().phase, OperationPhase::TransferPrepared);
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_stale_reports_require_a_new_generation_and_acknowledgement() {
    let world = World::new();
    let ready = world.ready();
    let ack = acknowledgement(&ready);
    let acknowledged = world
        .driver()
        .acknowledge(world.id(), OWNER, ack.clone())
        .unwrap();
    let mut moved = world.initial.clone();
    moved.head.as_mut().unwrap().sequence += 1;
    world.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(&moved).unwrap(),
    );
    assert_eq!(
        world
            .driver()
            .prepare(world.id(), OWNER, acknowledged.operation_generation.0),
        Err(Error::Stale)
    );
    let refreshed = world
        .driver()
        .publish_report(world.id(), OWNER, acknowledged.operation_generation.0)
        .unwrap();
    assert_eq!(refreshed.report_generation.0, 2);
    assert!(refreshed.acknowledgement.is_none());
    assert_ne!(
        refreshed.report.as_ref().unwrap().report_id,
        ready.report.as_ref().unwrap().report_id
    );
    assert!(world.driver().acknowledge(world.id(), OWNER, ack).is_err());
    assert!(
        world
            .driver()
            .prepare(world.id(), OWNER, refreshed.operation_generation.0)
            .is_err()
    );
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_acknowledgement_binds_every_identity_and_generation() {
    let world = World::new();
    let ready = world.ready();
    for field in 0..7 {
        let mut ack = acknowledgement(&ready);
        match field {
            0 => ack.actor.push_str("-other"),
            1 => ack.report_id.push('a'),
            2 => ack.expected_epoch = 2u64.into(),
            3 => ack.expected_revision.push('a'),
            4 => ack.report_generation = 2u64.into(),
            5 => ack.operation_generation = 4u64.into(),
            _ => ack.lifecycle_generation = 9u64.into(),
        }
        assert!(world.driver().acknowledge(world.id(), OWNER, ack).is_err());
        assert_eq!(world.status(), ready);
    }
    assert!(
        world
            .driver()
            .acknowledge(world.id(), "other-attempt", acknowledgement(&ready))
            .is_err()
    );
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_missing_foreign_or_unreadable_authority_never_claims_success() {
    for missing in [true, false] {
        let world = World::new();
        world.pending();
        world
            .memory
            .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
        assert_eq!(
            world.driver().dispatch(world.id(), OWNER, 5),
            Err(Error::Indeterminate)
        );
        if missing {
            world.memory.remove("authority/authority.json");
        } else {
            let mut foreign = world.initial.clone();
            foreign.revision = "f".repeat(32);
            world.memory.set_raw(
                "authority/authority.json",
                &serde_json::to_vec(&foreign).unwrap(),
            );
        }
        assert!(world.driver().reconcile(world.id(), OWNER).is_err());
        let status = world.status();
        assert!(status.indeterminate);
        assert!(status.terminal.is_none());
        assert_eq!(world.count(), 1);
    }
}

#[test]
fn phase_two_exact_pending_candidate_can_settle_after_late_delivery() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    let retained = world.driver().load(world.id()).unwrap();
    let candidate = retained.record.execution.unwrap().candidate.unwrap();
    world.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(&candidate).unwrap(),
    );
    let done = world.driver().reconcile(world.id(), OWNER).unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_cannot_seal_success_when_the_terminal_journal_write_is_unknown_and_absent() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "failover-operations", Fault::Before, 1, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert_eq!(world.count(), 1);
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER).unwrap().phase,
        OperationPhase::TransferPrepared
    );
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_matching_authority_does_not_replace_missing_exclusion_on_recovery() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "failover-operations", Fault::Before, 1, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    let mut restarted = world.driver();
    restarted.adapter.omit = Omit::Exclusion;
    assert_eq!(
        restarted.reconcile(world.id(), OWNER),
        Err(Error::MissingProof)
    );
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert!(world.status().terminal.is_none());
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER).unwrap().phase,
        OperationPhase::TransferPrepared
    );
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_existing_guard_refusals_are_not_bypassed() {
    for state in ["held", "write_enabled", "invalid"] {
        let world = World::new();
        world.pending();
        let guard = serde_json::json!({
            "schema": "vlite.lifecycle-guard/1",
            "tenant": "a".repeat(32),
            "operation_id": "b".repeat(32),
            "state": state,
        });
        world.memory.set_raw(
            "authority/lifecycle-guard.json",
            &serde_json::to_vec(&guard).unwrap(),
        );
        assert_eq!(
            world.driver().dispatch(world.id(), OWNER, 5),
            Err(Error::MissingProof)
        );
        assert_eq!(world.count(), 0);
    }
}

#[test]
fn phase_two_tampered_pending_or_terminal_records_fail_closed() {
    for field in [
        "candidate",
        "owner",
        "target",
        "report",
        "generation",
        "terminal",
    ] {
        let world = World::new();
        world.pending();
        if field == "terminal" {
            world.driver().dispatch(world.id(), OWNER, 5).unwrap();
        }
        let name = world.journal.object_name(world.id()).unwrap();
        let mut record: serde_json::Value =
            serde_json::from_slice(&world.memory.raw(&name).unwrap()).unwrap();
        match field {
            "candidate" => record["execution"]["candidate"]["revision"] = "f".repeat(32).into(),
            "owner" => record["execution"]["reservation"]["owner"] = "other".into(),
            "target" => {
                record["execution"]["reservation"]["target"]["authority_store_id"] = "other".into()
            }
            "report" => record["status"]["report"]["report_id"] = "f".repeat(64).into(),
            "generation" => record["status"]["operation_generation"] = "999".into(),
            _ => record["execution"]["terminal_digest"] = "f".repeat(64).into(),
        }
        world
            .memory
            .set_raw(&name, &serde_json::to_vec(&record).unwrap());
        assert_eq!(
            world.journal.status(world.id()),
            Err(OperationError::Corrupt)
        );
        assert!(world.driver().dispatch(world.id(), OWNER, 5).is_err());
    }
}

#[test]
fn phase_two_generation_overflow_and_missing_reservation_proof_refuse() {
    let world = World::new();
    let mut driver = world.driver();
    driver.adapter.reservation.generation = u64::MAX;
    assert!(driver.reserve(&world.accepted, OWNER).is_err());
    assert_eq!(world.status().phase, OperationPhase::Accepted);
    assert_eq!(world.count(), 0);
    assert!(
        !world
            .memory
            .names()
            .iter()
            .any(|name| name.contains("failover-reservations"))
    );
}

#[test]
fn phase_two_dispatch_detects_a_head_change_even_when_report_was_once_valid() {
    let world = World::new();
    world.pending();
    let mut moved = world.initial.clone();
    moved.head.as_mut().unwrap().sequence += 1;
    world.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(&moved).unwrap(),
    );
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Stale)
    );
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_cancel_is_cas_serialized_and_never_undoes_uncertain_dispatch() {
    let world = World::new();
    world.pending();
    let cancelled = world.driver().cancel(world.id(), OWNER, 5).unwrap();
    assert_eq!(cancelled.phase, OperationPhase::Cancelled);
    assert_eq!(cancelled.terminal, Some(TerminalOutcome::Cancelled));
    assert_eq!(world.status(), cancelled);
    assert!(world.driver().dispatch(world.id(), OWNER, 5).is_err());
    assert!(world.driver().dispatch(world.id(), OWNER, 6).is_err());
    assert!(world.driver().reserve(&world.accepted, OWNER).is_err());
    assert_eq!(world.count(), 0);

    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert!(world.driver().cancel(world.id(), OWNER, 6).is_err());
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_cancellation_wins_against_a_stale_dispatcher() {
    let world = World::new();
    world.pending();
    let memory = world.memory.clone();
    let adapter = world.adapter();
    let id = world.id().to_owned();
    world.memory.hook(Op::Put, "failover-operations", move || {
        let journal = OperationJournal::new(memory, "control/").unwrap();
        Driver::recording(&journal, adapter)
            .cancel(&id, OWNER, 5)
            .unwrap();
    });
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Conflict)
    );
    assert_eq!(world.status().phase, OperationPhase::Cancelled);
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_a_competing_authority_cas_cannot_be_misattributed() {
    let world = World::new();
    world.pending();
    let memory = world.memory.clone();
    let mut competitor = world.initial.clone();
    competitor.head.as_mut().unwrap().sequence += 1;
    world.memory.hook(Op::Put, "authority.json", move || {
        memory.set_raw(
            "authority/authority.json",
            &serde_json::to_vec(&competitor).unwrap(),
        );
    });
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Conflict)
    );
    assert!(world.status().terminal.is_none());
    assert!(world.status().indeterminate);
    assert_eq!(world.count(), 1);
    assert!(world.driver().dispatch(world.id(), OWNER, 6).is_err());
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_a_refreshed_pending_report_cannot_reuse_the_old_ticket_or_ack() {
    let world = World::new();
    let pending = world.pending();
    let old_ack = pending.acknowledgement.unwrap();
    let refreshed = world.driver().publish_report(world.id(), OWNER, 5).unwrap();
    assert_eq!(refreshed.phase, OperationPhase::ReportReady);
    assert_eq!(refreshed.report_generation.0, 2);
    assert!(refreshed.acknowledgement.is_none());
    assert!(world.driver().dispatch(world.id(), OWNER, 5).is_err());
    assert!(world.driver().dispatch(world.id(), OWNER, 6).is_err());
    assert!(
        world
            .driver()
            .acknowledge(world.id(), OWNER, old_ack)
            .is_err()
    );
    let acknowledged = world
        .driver()
        .acknowledge(world.id(), OWNER, acknowledgement(&refreshed))
        .unwrap();
    let pending = world
        .driver()
        .prepare(world.id(), OWNER, acknowledged.operation_generation.0)
        .unwrap();
    assert_eq!(
        world
            .driver()
            .dispatch(world.id(), OWNER, pending.operation_generation.0)
            .unwrap()
            .phase,
        OperationPhase::TransferPrepared
    );
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_lost_authority_read_after_applied_dispatch_resumes_by_read_only() {
    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Get, "authority.json", Fault::Before, 2, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.count(), 1);
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER).unwrap().phase,
        OperationPhase::TransferPrepared
    );
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_epoch_overflow_refuses_without_a_candidate_or_dispatch() {
    let world = World::new();
    let mut maximum = world.initial.clone();
    maximum.epoch = u64::MAX;
    maximum.head.as_mut().unwrap().epoch = u64::MAX;
    maximum.validate().unwrap();
    world.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(&maximum).unwrap(),
    );
    let ready = world.ready();
    let acknowledged = world
        .driver()
        .acknowledge(world.id(), OWNER, acknowledgement(&ready))
        .unwrap();
    assert_eq!(
        world
            .driver()
            .prepare(world.id(), OWNER, acknowledged.operation_generation.0),
        Err(Error::Invalid)
    );
    assert_eq!(world.status().phase, OperationPhase::Acknowledged);
    assert_eq!(world.count(), 0);
}

fn claim_name(world: &World, generation: u64) -> String {
    let mut reservation = world.adapter().reservation;
    reservation.generation = generation;
    reservation_name("control/", &reservation).unwrap()
}

fn claim_bytes(reservation: &Reservation) -> Vec<u8> {
    serde_json::to_vec(&ReservationRecord {
        schema: RESERVATION_SCHEMA.into(),
        reservation: reservation.clone(),
    })
    .unwrap()
}

#[test]
fn phase_two_reservation_is_a_create_only_claim_in_the_coordination_store() {
    let world = World::new();
    world.ready();
    let name = claim_name(&world, 8);
    assert!(name.starts_with("control/failover-reservations/"));
    assert!(name.ends_with("/00000000000000000008.json"));
    assert_eq!(
        world.memory.raw(&name).unwrap(),
        claim_bytes(&world.adapter().reservation)
    );

    let world = World::new();
    let mut foreign = world.adapter().reservation;
    foreign.operation_id = "other-operation".into();
    foreign.owner = "attempt-b".into();
    let name = claim_name(&world, 8);
    world.memory.set_raw(&name, &claim_bytes(&foreign));
    assert_eq!(
        world.driver().reserve(&world.accepted, OWNER),
        Err(Error::Conflict)
    );
    assert_eq!(world.status().phase, OperationPhase::Accepted);
    assert_eq!(world.memory.raw(&name).unwrap(), claim_bytes(&foreign));
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_reservation_claim_replay_is_idempotent_only_for_identical_bytes() {
    let world = World::new();
    world
        .memory
        .fault(Op::Put, "failover-reservations", Fault::After, 0, 1);
    assert_eq!(
        world
            .driver()
            .reserve(&world.accepted, OWNER)
            .unwrap()
            .phase,
        OperationPhase::Reserved
    );

    let world = World::new();
    world
        .memory
        .fault(Op::Put, "failover-reservations", Fault::Before, 0, 1);
    assert_eq!(
        world.driver().reserve(&world.accepted, OWNER),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.status().phase, OperationPhase::Accepted);

    let world = World::new();
    world
        .memory
        .fault(Op::Put, "failover-reservations", Fault::Refuse, 0, 1);
    assert_eq!(
        world.driver().reserve(&world.accepted, OWNER),
        Err(Error::Journal(OperationError::Unavailable))
    );
    assert_eq!(world.status().phase, OperationPhase::Accepted);
}

#[test]
fn phase_two_superseded_or_tampered_generation_refuses_every_step() {
    let world = World::new();
    world.pending();
    let newer = claim_name(&world, 9);
    let mut successor = world.adapter().reservation;
    successor.generation = 9;
    successor.owner = "attempt-b".into();
    world.memory.set_raw(&newer, &claim_bytes(&successor));
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Stale)
    );
    assert_eq!(world.status().phase, OperationPhase::TransferPending);
    assert_eq!(world.count(), 0);

    let world = World::new();
    world.driver().reserve(&world.accepted, OWNER).unwrap();
    let mut tampered = world.adapter().reservation;
    tampered.generation = 7;
    world
        .memory
        .set_raw(&claim_name(&world, 8), &claim_bytes(&tampered));
    assert_eq!(
        world.driver().publish_report(world.id(), OWNER, 2),
        Err(Error::Generation)
    );
    assert_eq!(world.status().phase, OperationPhase::Reserved);

    let world = World::new();
    let newer = claim_name(&world, 9);
    world.memory.set_raw(&newer, b"{}");
    assert_eq!(
        world.driver().reserve(&world.accepted, OWNER),
        Err(Error::Stale)
    );
    assert_eq!(world.status().phase, OperationPhase::Accepted);
    assert!(world.memory.raw(&claim_name(&world, 8)).is_none());

    let world = World::new();
    world.driver().reserve(&world.accepted, OWNER).unwrap();
    let directory = claim_name(&world, 8).replace("00000000000000000008.json", "");
    world
        .memory
        .set_raw(&format!("{directory}unexpected.json"), b"{}");
    assert_eq!(
        world.driver().publish_report(world.id(), OWNER, 2),
        Err(Error::Invalid)
    );
    assert_eq!(world.status().phase, OperationPhase::Reserved);
}

#[test]
fn phase_two_reservation_binding_mismatch_refuses_report_and_dispatch() {
    for tamper in [
        |r: &mut Reservation| r.owner = "attempt-b".into(),
        |r: &mut Reservation| r.tenant = "tenant-b".into(),
        |r: &mut Reservation| r.operation_id = "other-operation".into(),
        |r: &mut Reservation| r.target.app_resource_id.push('x'),
    ] {
        let world = World::new();
        world.pending();
        let mut foreign = world.adapter().reservation;
        tamper(&mut foreign);
        world
            .memory
            .set_raw(&claim_name(&world, 8), &claim_bytes(&foreign));
        assert_eq!(
            world.driver().dispatch(world.id(), OWNER, 5),
            Err(Error::Binding)
        );
        assert_eq!(world.status().phase, OperationPhase::TransferPending);
        assert_eq!(world.count(), 0);
    }

    let world = World::new();
    world.pending();
    let mut record: serde_json::Value =
        serde_json::from_slice(&world.memory.raw(&claim_name(&world, 8)).unwrap()).unwrap();
    record["schema"] = "vlite.failover-reservation/0".into();
    world.memory.set_raw(
        &claim_name(&world, 8),
        &serde_json::to_vec(&record).unwrap(),
    );
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Invalid)
    );
    assert_eq!(world.count(), 0);
}

#[test]
fn phase_two_absent_or_unreadable_reservation_claim_refuses() {
    let world = World::new();
    world.pending();
    world.memory.remove(&claim_name(&world, 8));
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::MissingProof)
    );
    assert_eq!(world.status().phase, OperationPhase::TransferPending);
    assert_eq!(world.count(), 0);

    for (op, fault, error) in [
        (Op::Get, Fault::Before, Error::Indeterminate),
        (
            Op::Get,
            Fault::Refuse,
            Error::Journal(OperationError::Unavailable),
        ),
        (Op::List, Fault::Before, Error::Indeterminate),
        (
            Op::List,
            Fault::Refuse,
            Error::Journal(OperationError::Unavailable),
        ),
    ] {
        let world = World::new();
        world.pending();
        world.memory.fault(op, "failover-reservations", fault, 0, 1);
        assert_eq!(world.driver().dispatch(world.id(), OWNER, 5), Err(error));
        assert_eq!(world.status().phase, OperationPhase::TransferPending);
        assert_eq!(world.count(), 0);
    }

    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Get, "failover-reservations", Fault::Before, 1, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    assert_eq!(world.count(), 0);
}

/// Review F1: a successor generation publishes its claim through `reserve`
/// after this dispatcher's last claim re-read, just before its authority CAS.
/// The older CAS must lose; a later reconcile noticing the claim is too late.
#[test]
fn phase_two_a_newer_reservation_retires_an_already_checked_authority_cas() {
    let world = World::new();
    world.pending();
    let mut intent = world.accepted.intent.intent.clone();
    intent.target.lifecycle_generation = 8u64.into();
    let successor = world.journal.accept("operator", "key-b", &intent).unwrap();
    let successor_id = successor.intent.operation_id.clone();
    let mut adapter = world.adapter();
    adapter.target = intent.target.clone();
    adapter.reservation = Reservation {
        operation_id: successor_id.clone(),
        owner: "attempt-b".into(),
        tenant: "tenant-a".into(),
        generation: 9,
        target: intent.target,
    };
    let memory = world.memory.clone();
    world
        .memory
        .hook(Op::Put, "authority/authority.json", move || {
            let journal = OperationJournal::new(memory, "control/").unwrap();
            let reserved = Driver::recording(&journal, adapter)
                .reserve(&successor, "attempt-b")
                .unwrap();
            assert_eq!(reserved.phase, OperationPhase::Reserved);
        });
    assert!(world.driver().dispatch(world.id(), OWNER, 5).is_err());
    assert_eq!(world.count(), 1);
    assert_eq!(
        world.adapter().store().read().unwrap().record,
        world.initial
    );
    assert!(world.status().terminal.is_none());
    assert_eq!(
        world
            .journal
            .status(&successor_id)
            .unwrap()
            .unwrap()
            .status
            .phase,
        OperationPhase::Reserved
    );
}

/// A claim takes effect only once the authority barrier retired every
/// version an older generation could have read; until then reserve refuses.
#[test]
fn phase_two_reservation_refuses_until_authority_versions_are_retired() {
    for (fault, error) in [
        (Fault::Before, Some(Error::Indeterminate)),
        (Fault::Refuse, Some(Error::Indeterminate)),
        (Fault::After, None),
    ] {
        let world = World::new();
        let before = world.adapter().store().read().unwrap();
        world.memory.fault(Op::Put, "authority.json", fault, 0, 1);
        let first = world.driver().reserve(&world.accepted, OWNER);
        if let Some(error) = error {
            assert_eq!(first, Err(error));
            assert_eq!(world.status().phase, OperationPhase::Accepted);
            assert!(world.memory.raw(&claim_name(&world, 8)).is_some());
            let retried = world.driver().reserve(&world.accepted, OWNER).unwrap();
            assert_eq!(retried.phase, OperationPhase::Reserved);
        } else {
            assert_eq!(first.unwrap().phase, OperationPhase::Reserved);
        }
        let after = world.adapter().store().read().unwrap();
        assert_eq!(after.record, before.record);
        assert_ne!(after.etag, before.etag);
        assert_eq!(world.count(), 0);
    }

    let world = World::new();
    world.memory.remove("authority/authority.json");
    assert_eq!(
        world.driver().reserve(&world.accepted, OWNER),
        Err(Error::MissingProof)
    );
    assert_eq!(world.status().phase, OperationPhase::Accepted);
}

/// Review F2: every reconcile re-reads the claim right after the owner check,
/// including a sealed `TransferPrepared` result. Historical success is never
/// returned as current authority once the claim is absent, superseded,
/// corrupt or unreadable; the retained journal is left untouched.
#[test]
fn phase_two_terminal_reconcile_rechecks_the_reservation_claim() {
    let superseded = |world: &World| {
        let mut successor = world.adapter().reservation;
        successor.generation = 9;
        successor.owner = "attempt-b".into();
        world
            .memory
            .set_raw(&claim_name(world, 9), &claim_bytes(&successor));
    };
    type Tamper = fn(&World);
    let cases: [(Tamper, Error); 6] = [
        (|w| w.memory.remove(&claim_name(w, 8)), Error::MissingProof),
        (superseded, Error::Stale),
        (
            |w| w.memory.set_raw(&claim_name(w, 8), b"{}"),
            Error::Invalid,
        ),
        (
            |w| {
                w.memory
                    .fault(Op::List, "failover-reservations", Fault::Before, 0, 1)
            },
            Error::Indeterminate,
        ),
        (
            |w| {
                w.memory
                    .fault(Op::Get, "failover-reservations", Fault::Before, 0, 1)
            },
            Error::Indeterminate,
        ),
        (
            |w| {
                w.memory
                    .fault(Op::Get, "failover-reservations", Fault::Refuse, 0, 1)
            },
            Error::Journal(OperationError::Unavailable),
        ),
    ];
    for (tamper, error) in cases {
        let world = World::new();
        world.pending();
        let done = world.driver().dispatch(world.id(), OWNER, 5).unwrap();
        assert_eq!(done.phase, OperationPhase::TransferPrepared);
        let name = world.journal.object_name(world.id()).unwrap();
        let sealed = world.memory.raw(&name).unwrap();
        tamper(&world);
        assert_eq!(world.driver().reconcile(world.id(), OWNER), Err(error));
        assert_eq!(world.memory.raw(&name).unwrap(), sealed);
        assert_eq!(world.status(), done);
        assert_eq!(world.count(), 1);
    }
}

/// Review F2, nonterminal: a missing or superseded claim takes precedence over
/// the unchanged, foreign or unreadable authority outcomes of `Reconciling`.
#[test]
fn phase_two_reconciling_checks_the_claim_before_reading_authority() {
    for authority in ["unchanged", "foreign", "missing", "candidate"] {
        for (superseded, error) in [(false, Error::MissingProof), (true, Error::Stale)] {
            let world = World::new();
            world.pending();
            world
                .memory
                .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
            assert_eq!(
                world.driver().dispatch(world.id(), OWNER, 5),
                Err(Error::Indeterminate)
            );
            let retained = world.driver().load(world.id()).unwrap();
            match authority {
                "foreign" => {
                    let mut foreign = world.initial.clone();
                    foreign.revision = "f".repeat(32);
                    world.memory.set_raw(
                        "authority/authority.json",
                        &serde_json::to_vec(&foreign).unwrap(),
                    );
                }
                "missing" => world.memory.remove("authority/authority.json"),
                "candidate" => {
                    let candidate = retained.record.execution.unwrap().candidate.unwrap();
                    world.memory.set_raw(
                        "authority/authority.json",
                        &serde_json::to_vec(&candidate).unwrap(),
                    );
                }
                _ => {}
            }
            if superseded {
                let mut successor = world.adapter().reservation;
                successor.generation = 9;
                successor.owner = "attempt-b".into();
                world
                    .memory
                    .set_raw(&claim_name(&world, 9), &claim_bytes(&successor));
            } else {
                world.memory.remove(&claim_name(&world, 8));
            }
            assert_eq!(world.driver().reconcile(world.id(), OWNER), Err(error));
            let status = world.status();
            assert_eq!(status.phase, OperationPhase::Reconciling);
            assert!(status.indeterminate);
            assert!(status.terminal.is_none());
            assert_eq!(world.count(), 1);
        }
    }
}

/// A phase the S5 tests drive a fresh world to before acting on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum At {
    Reserved,
    ReportReady,
    Acknowledged,
    TransferPending,
    Reconciling,
    TransferPrepared,
}

impl World {
    /// Drives this world to `at` and returns the status there.
    fn at(&self, at: At) -> Status {
        match at {
            At::Reserved => self.driver().reserve(&self.accepted, OWNER).unwrap(),
            At::ReportReady => self.ready(),
            At::Acknowledged => {
                let ready = self.ready();
                self.driver()
                    .acknowledge(self.id(), OWNER, acknowledgement(&ready))
                    .unwrap()
            }
            At::TransferPending => self.pending(),
            At::Reconciling => {
                self.pending();
                self.memory
                    .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
                assert_eq!(
                    self.driver().dispatch(self.id(), OWNER, 5),
                    Err(Error::Indeterminate)
                );
                self.status()
            }
            At::TransferPrepared => {
                self.pending();
                self.driver().dispatch(self.id(), OWNER, 5).unwrap()
            }
        }
    }
}

type ClaimTamper = fn(&World);

/// Each way the reservation claim can stop proving the reservation, and the
/// refusal `check_claim` gives for it.
fn claim_tampers() -> [(&'static str, ClaimTamper, Error); 7] {
    [
        (
            "removed",
            |w| w.memory.remove(&claim_name(w, 8)),
            Error::MissingProof,
        ),
        (
            "superseded",
            |w| {
                let mut successor = w.adapter().reservation;
                successor.generation = 9;
                successor.owner = "attempt-b".into();
                w.memory
                    .set_raw(&claim_name(w, 9), &claim_bytes(&successor));
            },
            Error::Stale,
        ),
        (
            "corrupt",
            |w| w.memory.set_raw(&claim_name(w, 8), b"{}"),
            Error::Invalid,
        ),
        (
            "list unknown",
            |w| {
                w.memory
                    .fault(Op::List, "failover-reservations", Fault::Before, 0, 1)
            },
            Error::Indeterminate,
        ),
        (
            "list refused",
            |w| {
                w.memory
                    .fault(Op::List, "failover-reservations", Fault::Refuse, 0, 1)
            },
            Error::Journal(OperationError::Unavailable),
        ),
        (
            "get unknown",
            |w| {
                w.memory
                    .fault(Op::Get, "failover-reservations", Fault::Before, 0, 1)
            },
            Error::Indeterminate,
        ),
        (
            "get refused",
            |w| {
                w.memory
                    .fault(Op::Get, "failover-reservations", Fault::Refuse, 0, 1)
            },
            Error::Journal(OperationError::Unavailable),
        ),
    ]
}

/// DD-009 S5 G3/T4: every acting transition re-reads the exact reservation
/// claim before it writes anything, not only report, prepare, dispatch and
/// reconcile (F2). Acknowledgement and cancellation are journal transitions
/// of the reservation too: with the claim absent, superseded, corrupt or
/// unreadable each one refuses with the journal, the authority and the
/// dispatch count unchanged. An unknown read refuses like the rest, so an
/// uncertain claim keeps the operation (and its slot) where it was.
#[test]
fn phase_two_every_acting_transition_rechecks_the_reservation_claim() {
    #[derive(Clone, Copy, Debug)]
    enum Step {
        Report,
        Acknowledge,
        Prepare,
        Cancel,
        Dispatch,
        Reconcile,
    }
    let cases = [
        (At::Reserved, Step::Report),
        (At::Reserved, Step::Cancel),
        (At::ReportReady, Step::Report),
        (At::ReportReady, Step::Acknowledge),
        (At::ReportReady, Step::Cancel),
        (At::Acknowledged, Step::Report),
        (At::Acknowledged, Step::Prepare),
        (At::Acknowledged, Step::Cancel),
        (At::TransferPending, Step::Report),
        (At::TransferPending, Step::Dispatch),
        (At::TransferPending, Step::Cancel),
        (At::Reconciling, Step::Reconcile),
        (At::TransferPrepared, Step::Reconcile),
    ];
    let mut admitted = Vec::new();
    for (at, step) in cases {
        for (tamper_name, tamper, error) in claim_tampers() {
            let world = World::new();
            let status = world.at(at);
            let name = world.journal.object_name(world.id()).unwrap();
            let journal = world.memory.raw(&name).unwrap();
            let authority = world.memory.raw("authority/authority.json").unwrap();
            let count = world.count();
            tamper(&world);
            let generation = status.operation_generation.0;
            let mut driver = world.driver();
            let result = match step {
                Step::Report => driver.publish_report(world.id(), OWNER, generation),
                Step::Acknowledge => {
                    driver.acknowledge(world.id(), OWNER, acknowledgement(&status))
                }
                Step::Prepare => driver.prepare(world.id(), OWNER, generation),
                Step::Cancel => driver.cancel(world.id(), OWNER, generation),
                Step::Dispatch => driver.dispatch(world.id(), OWNER, generation),
                Step::Reconcile => driver.reconcile(world.id(), OWNER),
            };
            if result != Err(error)
                || world.memory.raw(&name).unwrap() != journal
                || world.memory.raw("authority/authority.json").unwrap() != authority
                || world.count() != count
            {
                let result = result.map(|status| status.phase);
                admitted.push(format!("{at:?} {step:?} {tamper_name}: {result:?}"));
            }
        }
    }
    assert!(
        admitted.is_empty(),
        "not refused by the claim re-read: {admitted:#?}"
    );
}

/// Runs `change` once, just before the second authority read of the next
/// driver step: for `publish_report`, between the observation its report is
/// built from and its validation read.
fn before_second_authority_read(world: &World, change: impl FnOnce() + Send + 'static) {
    let memory = world.memory.clone();
    world
        .memory
        .hook(Op::Get, "authority/authority.json", move || {
            memory.hook(Op::Get, "authority/authority.json", change);
        });
}

type AuthorityChange = fn(&Arc<Memory>);

/// Authority changes that land between two reads: a barrier (same record,
/// new ETag), a head advance, and a rival transfer to the next epoch.
fn authority_changes() -> [(&'static str, AuthorityChange); 3] {
    [
        ("barrier", |memory| {
            AuthorityStore::new(memory.clone(), "authority/".into())
                .barrier()
                .unwrap()
                .unwrap();
        }),
        ("head advance", |memory| {
            let store = AuthorityStore::new(memory.clone(), "authority/".into());
            let mut moved = store.read().unwrap().record;
            moved.head.as_mut().unwrap().sequence += 1;
            memory.set_raw(
                "authority/authority.json",
                &serde_json::to_vec(&moved).unwrap(),
            );
        }),
        ("rival transfer", |memory| {
            let store = AuthorityStore::new(memory.clone(), "authority/".into());
            let current = store.read().unwrap();
            store
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
        }),
    ]
}

/// DD-009 S5 G5/T5: the loss report and the expected snapshot the transfer
/// CAS is later conditioned on come from one authority observation. A
/// change landing between that observation and the validation read
/// (barrier only, head advance or rival transfer) refuses `Stale` with the
/// journal unchanged; a retry observes once more and both its report and
/// its snapshot are that observation. A barrier-only change keeps the
/// report's content and ID: the report has no ETag.
#[test]
fn phase_two_report_and_expected_snapshot_come_from_one_observation() {
    let mut failures = Vec::new();
    for (name, change) in authority_changes() {
        let world = World::new();
        world.driver().reserve(&world.accepted, OWNER).unwrap();
        let before = failover::build_report(&world.adapter().store(), None, None).unwrap();
        let journal_name = world.journal.object_name(world.id()).unwrap();
        let journal = world.memory.raw(&journal_name).unwrap();
        let memory = world.memory.clone();
        before_second_authority_read(&world, move || change(&memory));
        let first = world.driver().publish_report(world.id(), OWNER, 2);
        if first != Err(Error::Stale) || world.memory.raw(&journal_name).unwrap() != journal {
            failures.push(format!("{name}: {:?}", first.map(|status| status.phase)));
            continue;
        }
        let ready = world.driver().publish_report(world.id(), OWNER, 2).unwrap();
        let current = world.adapter().store().read().unwrap();
        let execution = world
            .driver()
            .load(world.id())
            .unwrap()
            .record
            .execution
            .unwrap();
        let report = failover::build_report(&world.adapter().store(), None, None).unwrap();
        assert_eq!(ready.phase, OperationPhase::ReportReady, "{name}");
        assert_eq!(execution.expected, Some(current.into()), "{name}");
        assert_eq!(execution.report, Some(report.clone()), "{name}");
        if name == "barrier" {
            assert_eq!(report, before, "a barrier leaves the report unchanged");
        }
        assert_eq!(world.count(), 0, "{name}");
    }
    assert!(
        failures.is_empty(),
        "split report/snapshot observations admitted: {failures:#?}"
    );
}

/// DD-009 S5 G5/T5: dispatch's CAS is conditioned on the retained expected
/// snapshot, never on a version read after its last check. A barrier that
/// lands right after dispatch's last validation read retires that version:
/// the CAS loses, nothing transfers and the journal stays `Reconciling`.
#[test]
fn phase_two_transfer_cas_is_conditioned_on_the_retained_snapshot() {
    let world = World::new();
    world.pending();
    let memory = world.memory.clone();
    // Dispatch reads the authority before persisting its ticket and again
    // after; the barrier runs just after that second read.
    world
        .memory
        .hook(Op::Get, "authority/authority.json", move || {
            let second = memory.clone();
            memory.hook(Op::Get, "authority/authority.json", move || {
                let barrier = second.clone();
                second.hook_nth(0, move || {
                    AuthorityStore::new(barrier, "authority/".into())
                        .barrier()
                        .unwrap()
                        .unwrap();
                });
            });
        });
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Conflict)
    );
    assert!(!world.memory.disarm_nth(), "the barrier ran");
    assert_eq!(world.count(), 1);
    let status = world.status();
    assert_eq!(status.phase, OperationPhase::Reconciling);
    assert!(status.terminal.is_none());
    assert_eq!(
        world.adapter().store().read().unwrap().record,
        world.initial
    );
}

/// The report is the authority observation's alone: caller-supplied
/// diagnostics in the intent are not verified evidence, so a report for
/// such an intent is refused before anything is observed or written.
#[test]
fn phase_two_caller_diagnostics_never_enter_the_report() {
    let world = World::new();
    let mut intent = world.accepted.intent.intent.clone();
    intent.diagnostics = Some(failover::api::Diagnostics {
        provenance: "operator-supplied".into(),
        content_digest: "a".repeat(64),
        observation: None,
        archive_status: None,
    });
    let accepted = world.journal.accept("operator", "key-d", &intent).unwrap();
    let id = accepted.intent.operation_id.clone();
    let driver = || {
        let mut driver = world.driver();
        driver.adapter.reservation.operation_id = id.clone();
        driver
    };
    driver().reserve(&accepted, OWNER).unwrap();
    let name = world.journal.object_name(&id).unwrap();
    let journal = world.memory.raw(&name).unwrap();
    assert_eq!(
        driver().publish_report(&id, OWNER, 2),
        Err(Error::MissingProof)
    );
    assert_eq!(world.memory.raw(&name).unwrap(), journal);
}

/// A successor failover of the same target one lifecycle generation later:
/// reservation generation 9, owner `attempt-b`.
fn successor(world: &World) -> (AcceptedOperation, RecordingAdapter) {
    let mut intent = world.accepted.intent.intent.clone();
    intent.target.lifecycle_generation = 8u64.into();
    let accepted = world.journal.accept("operator", "key-b", &intent).unwrap();
    let mut adapter = world.adapter();
    adapter.target = intent.target.clone();
    adapter.reservation = Reservation {
        operation_id: accepted.intent.operation_id.clone(),
        owner: "attempt-b".into(),
        tenant: "tenant-a".into(),
        generation: 9,
        target: intent.target,
    };
    (accepted, adapter)
}

/// Every object in the store with its version, to prove a read wrote
/// nothing: a barrier rewrites the same bytes and changes only the version.
fn objects(world: &World) -> Vec<(String, Vec<u8>, String)> {
    let names = world.memory.names();
    names
        .into_iter()
        .map(|name| {
            let blob = world.memory.get(&name, u64::MAX).unwrap();
            (name, blob.bytes, blob.etag)
        })
        .collect()
}

/// The old operation is superseded: its history settles read-only and the
/// current-permission path keeps refusing. Neither writes anything or
/// issues another CAS.
fn settled_as_history(world: &World, history: Result<TransferHistory, Error>) {
    let before = objects(world);
    let dispatches = world.count();
    assert_eq!(world.driver().history(world.id()), history);
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER),
        Err(Error::Stale)
    );
    assert_eq!(objects(world), before, "history or reconcile wrote");
    assert_eq!(world.count(), dispatches, "history or reconcile dispatched");
}

/// DD-009 S5 G4/T7: a newer reservation's barrier orders an old transfer T
/// on one side or the other, and the old operation's T is settled as
/// history either way: never erased, sealed, dispatched again or returned
/// as a current grant (`reconcile` stays `Stale`, F2). The newer report
/// reads whatever the authority is after the barrier.
#[test]
fn phase_two_barrier_orders_both_sides_without_erasing_the_old_transfer() {
    // Side 1: the newer claim and barrier land after the old dispatch's
    // checks, just before its CAS, which then loses.
    let world = World::new();
    world.pending();
    let (newer, adapter) = successor(&world);
    let memory = world.memory.clone();
    let accepted = newer.clone();
    world
        .memory
        .hook(Op::Put, "authority/authority.json", move || {
            let journal = OperationJournal::new(memory, "control/").unwrap();
            Driver::recording(&journal, adapter)
                .reserve(&accepted, "attempt-b")
                .unwrap();
        });
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Stale)
    );
    assert_eq!(world.count(), 1);
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
    settled_as_history(&world, Ok(TransferHistory::Lost));
    assert_eq!(
        world.adapter().store().read().unwrap().record,
        world.initial
    );

    // Side 2: the old CAS lands first, then the newer reservation. Sealed
    // and unsealed (the old reconcile lost its exclusion proof) alike.
    for sealed in [true, false] {
        let world = World::new();
        world.pending();
        let mut old = world.adapter();
        if !sealed {
            old.lose_proof_at = Some(3);
        }
        let dispatched = Driver::recording(&world.journal, old).dispatch(world.id(), OWNER, 5);
        assert_eq!(
            dispatched.map(|status| status.phase),
            if sealed {
                Ok(OperationPhase::TransferPrepared)
            } else {
                Err(Error::MissingProof)
            }
        );
        let retained = world.driver().load(world.id()).unwrap().record;
        let candidate = retained.execution.unwrap().candidate.unwrap();
        assert_eq!(world.adapter().store().read().unwrap().record, candidate);
        let (newer, adapter) = successor(&world);
        let mut driver = Driver::recording(&world.journal, adapter);
        driver.reserve(&newer, "attempt-b").unwrap();
        driver
            .publish_report(&newer.intent.operation_id, "attempt-b", 2)
            .unwrap();
        settled_as_history(&world, Ok(TransferHistory::Landed));
        // The newer report reads E+1 with the old head frozen as its base;
        // nothing was rolled back.
        let execution = driver
            .load(&newer.intent.operation_id)
            .unwrap()
            .record
            .execution
            .unwrap();
        let expected = execution.expected.unwrap();
        assert_eq!(expected.record, candidate, "sealed: {sealed}");
        let report = execution.report.unwrap();
        assert_eq!(report.epoch, world.initial.epoch + 1);
        assert_eq!(report.phase, Phase::Recovering);
        assert_eq!(report.archived, world.initial.head);
        assert_eq!(world.count(), 1);
    }
}

/// DD-009 S5 G4: the other histories. An operation that never dispatched
/// (still `TransferPending`, or cancelled) settles `NotDispatched`. An
/// uncertain CAS whose version is not yet retired stays `Indeterminate`
/// until a barrier makes it `Lost`. A landed T that the authority then moved
/// past is `Overtaken`, never `Landed` or `Lost`.
#[test]
fn phase_two_history_never_guesses_an_old_transfer() {
    let supersede = |world: &World| {
        let (newer, adapter) = successor(world);
        Driver::recording(&world.journal, adapter)
            .reserve(&newer, "attempt-b")
            .unwrap();
    };
    for cancelled in [false, true] {
        let world = World::new();
        let pending = world.pending();
        if cancelled {
            world
                .driver()
                .cancel(world.id(), OWNER, pending.operation_generation.0)
                .unwrap();
        }
        supersede(&world);
        let before = objects(&world);
        assert_eq!(
            world.driver().history(world.id()),
            Ok(TransferHistory::NotDispatched)
        );
        assert_eq!(objects(&world), before);
        assert_eq!(world.count(), 0);
    }

    let world = World::new();
    world.pending();
    world
        .memory
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_eq!(
        world.driver().dispatch(world.id(), OWNER, 5),
        Err(Error::Indeterminate)
    );
    assert_eq!(
        world.driver().history(world.id()),
        Err(Error::Indeterminate)
    );
    supersede(&world);
    settled_as_history(&world, Ok(TransferHistory::Lost));

    let world = World::new();
    world.pending();
    let mut old = world.adapter();
    old.lose_proof_at = Some(3);
    Driver::recording(&world.journal, old)
        .dispatch(world.id(), OWNER, 5)
        .unwrap_err();
    supersede(&world);
    let store = world.adapter().store();
    let landed = store.read().unwrap();
    store.claim(&landed, NOW).unwrap();
    settled_as_history(&world, Ok(TransferHistory::Overtaken));
}

/// DD-009 S5 review CR-S5-3: an operation without an execution was never
/// reserved, so it never dispatched. `history` settles both such records
/// `NotDispatched`, read-only: the accepted one, and the one
/// `cancel_accepted` writes. An execution-less record that is neither,
/// exactly, is refused and never settled.
#[test]
fn phase_two_history_settles_an_operation_cancelled_before_any_reservation() {
    let cancel = |world: &World| {
        let generation = world.status().operation_generation.0;
        let cancelled = world
            .journal
            .cancel_accepted(world.id(), "operator", generation)
            .unwrap();
        assert_eq!(cancelled.status.phase, OperationPhase::Cancelled);
    };
    for cancelled in [false, true] {
        let world = World::new();
        if cancelled {
            cancel(&world);
        }
        let before = objects(&world);
        assert_eq!(
            world.driver().history(world.id()),
            Ok(TransferHistory::NotDispatched),
            "cancelled: {cancelled}"
        );
        assert_eq!(objects(&world), before, "history wrote");
        assert_eq!(world.count(), 0);
    }

    let world = World::new();
    cancel(&world);
    let name = world.journal.object_name(world.id()).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_slice(&world.memory.raw(&name).unwrap()).unwrap();
    record["status"]["operation_generation"] = "3".into();
    world
        .memory
        .set_raw(&name, &serde_json::to_vec(&record).unwrap());
    let before = objects(&world);
    assert_eq!(
        world.driver().history(world.id()),
        Err(Error::Journal(OperationError::Corrupt))
    );
    assert_eq!(objects(&world), before, "history wrote");
    assert_eq!(world.count(), 0);
}

fn put_authority(world: &World, record: &Record) {
    world.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(record).unwrap(),
    );
}

fn retained_execution(world: &World) -> Execution {
    let record = world.driver().load(world.id()).unwrap().record;
    record.execution.unwrap()
}

#[test]
fn phase_two_history_rejects_matching_revision_with_foreign_base() {
    let world = World::new();
    world.at(At::Reconciling);
    let own = retained_execution(&world).candidate.unwrap();
    assert!(own.base.is_some());
    let mut other = own.clone();
    other.base = None;
    other.validate().unwrap();
    assert_ne!(other, own);
    assert_eq!(other.revision, own.revision);
    put_authority(&world, &other);
    let before = objects(&world);
    assert_eq!(
        world.driver().history(world.id()),
        Ok(TransferHistory::Overtaken)
    );
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER),
        Err(Error::Conflict)
    );
    assert_eq!(objects(&world), before, "history or reconcile wrote");
    assert_eq!(world.count(), 1);
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
}

#[test]
fn phase_two_history_refuses_terminal_seal_suffix_corruption() {
    let world = World::new();
    world.at(At::TransferPrepared);
    let name = world.journal.object_name(world.id()).unwrap();
    let mut record: serde_json::Value =
        serde_json::from_slice(&world.memory.raw(&name).unwrap()).unwrap();
    let old = record["execution"]["terminal_digest"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(old.len(), 64);
    let mut changed = old[..63].to_string();
    changed.push(if old.ends_with('0') { '1' } else { '0' });
    assert_ne!(changed, old);
    assert_eq!(&changed[..63], &old[..63]);
    record["execution"]["terminal_digest"] = changed.into();
    world
        .memory
        .set_raw(&name, &serde_json::to_vec(&record).unwrap());
    let before = objects(&world);
    assert_eq!(
        world.journal.status(world.id()),
        Err(OperationError::Corrupt)
    );
    assert_eq!(
        world.driver().history(world.id()),
        Err(Error::Journal(OperationError::Corrupt))
    );
    assert_eq!(objects(&world), before, "status or history wrote");
    assert_eq!(world.count(), 1);
}

#[test]
fn phase_two_reconcile_rejects_candidate_under_the_expected_etag() {
    let world = World::new();
    world.at(At::Reconciling);
    let execution = retained_execution(&world);
    let mut driver = world.driver();
    driver.adapter.authority_override = Some(Snapshot {
        record: execution.candidate.unwrap(),
        etag: execution.expected.unwrap().etag,
    });
    let before = objects(&world);
    assert_eq!(
        driver.reconcile(world.id(), OWNER),
        Err(Error::Indeterminate)
    );
    assert_eq!(objects(&world), before, "reconcile wrote");
    assert_eq!(world.count(), 1);
    let status = world.status();
    assert_eq!(status.phase, OperationPhase::Reconciling);
    assert!(status.indeterminate);
    assert!(status.terminal.is_none());
}

#[test]
fn phase_two_history_settles_each_undispatched_execution_phase() {
    for at in [
        At::Reserved,
        At::ReportReady,
        At::Acknowledged,
        At::TransferPending,
    ] {
        let world = World::new();
        world.at(at);
        let before = objects(&world);
        assert_eq!(
            world.driver().history(world.id()),
            Ok(TransferHistory::NotDispatched),
            "{at:?}"
        );
        assert_eq!(objects(&world), before, "{at:?}: history wrote");
        assert_eq!(world.count(), 0, "{at:?}: history dispatched");
    }
}

/// One input of the transfer candidate's revision digest (`candidate`).
#[derive(Clone, Copy, Debug)]
enum DigestInput {
    OperationId,
    Reservation,
    ExpectedEtag,
    ReportId,
}

/// DD-009 S5 review CR-S5-4: a T whose candidate differs from this
/// operation's in exactly one digest input writes the same record except
/// for the revision. Neither `history` nor the settling `reconcile` may
/// attribute it to this operation: it is `Overtaken` and a `Conflict`, and
/// nothing is written. The variant comes from the production `candidate`,
/// so a digest that dropped the input would make it this operation's own.
fn landed_only_from_the_exact_candidate(input: DigestInput) {
    let world = World::new();
    world.at(At::Reconciling);
    let mut operation = world.driver().load(world.id()).unwrap().record.intent;
    let mut execution = retained_execution(&world);
    let own = execution.candidate.clone().unwrap();
    match input {
        DigestInput::OperationId => operation.operation_id = "f".repeat(64),
        DigestInput::Reservation => execution.reservation.owner = "attempt-b".into(),
        DigestInput::ExpectedEtag => execution.expected.as_mut().unwrap().etag = "\"999\"".into(),
        DigestInput::ReportId => execution.report.as_mut().unwrap().report_id = "f".repeat(64),
    }
    let variant = candidate(&operation, &execution).unwrap();
    let mut same = variant.clone();
    same.revision.clone_from(&own.revision);
    assert_eq!(same, own, "{input:?}: only the revision may differ");
    put_authority(&world, &variant);
    let before = objects(&world);
    assert_eq!(
        world.driver().history(world.id()),
        Ok(TransferHistory::Overtaken),
        "{input:?}"
    );
    assert_eq!(
        world.driver().reconcile(world.id(), OWNER),
        Err(Error::Conflict),
        "{input:?}"
    );
    assert_eq!(
        objects(&world),
        before,
        "{input:?}: history or reconcile wrote"
    );
    assert_eq!(world.count(), 1, "{input:?}");
    assert_eq!(world.status().phase, OperationPhase::Reconciling);
}

#[test]
fn phase_two_landed_needs_this_operation_id() {
    landed_only_from_the_exact_candidate(DigestInput::OperationId);
}

#[test]
fn phase_two_landed_needs_this_reservation() {
    landed_only_from_the_exact_candidate(DigestInput::Reservation);
}

#[test]
fn phase_two_landed_needs_this_expected_etag() {
    landed_only_from_the_exact_candidate(DigestInput::ExpectedEtag);
}

#[test]
fn phase_two_landed_needs_this_report_id() {
    landed_only_from_the_exact_candidate(DigestInput::ReportId);
}

type HistoryChange = fn(&World, &mut RecordingAdapter);

/// A refusal row: its name, a change before the reservation, a change once
/// the dispatch is uncertain, and the error `history` must return.
type HistoryRefusal = (&'static str, fn(&World), HistoryChange, Error);

/// What `history` refuses rather than settle, and with which error.
fn history_refusals() -> [HistoryRefusal; 9] {
    fn none(_: &World) {}
    fn foreign(world: &World, change: fn(&mut Record)) {
        let mut record = world.initial.clone();
        change(&mut record);
        record.validate().unwrap();
        put_authority(world, &record);
    }
    [
        (
            "foreign installation",
            none,
            |w, _| foreign(w, |r| r.installation_id = "installation-b".into()),
            Error::Binding,
        ),
        (
            "foreign scope",
            none,
            |w, _| foreign(w, |r| r.scope_id = "scope-b".into()),
            Error::Binding,
        ),
        (
            "foreign lineage",
            none,
            |w, _| foreign(w, |r| r.lineage = "fedcba9876543210".into()),
            Error::Binding,
        ),
        (
            "empty ETag",
            none,
            |w, adapter| {
                adapter.authority_override = Some(Snapshot {
                    record: retained_execution(w).candidate.unwrap(),
                    etag: String::new(),
                })
            },
            Error::Invalid,
        ),
        (
            "the expected ETag with other content",
            none,
            |w, adapter| {
                let execution = retained_execution(w);
                adapter.authority_override = Some(Snapshot {
                    record: execution.candidate.unwrap(),
                    etag: execution.expected.unwrap().etag,
                })
            },
            Error::Invalid,
        ),
        (
            "a lower epoch",
            // E is 2 here, so the epoch-1 record is valid and lower.
            |w| {
                let mut later = w.initial.clone();
                later.epoch = 2;
                later.head.as_mut().unwrap().epoch = 2;
                later.validate().unwrap();
                put_authority(w, &later);
            },
            |w, _| put_authority(w, &w.initial),
            Error::Invalid,
        ),
        (
            "an unparseable journal",
            none,
            |w, _| {
                let name = w.journal.object_name(w.id()).unwrap();
                w.memory.set_raw(&name, b"{");
            },
            Error::Journal(OperationError::Corrupt),
        ),
        (
            "a journal candidate rewritten to the authority's record",
            none,
            |w, _| {
                let mut record = retained_execution(w).candidate.unwrap();
                record.revision = "f".repeat(32);
                put_authority(w, &record);
                let name = w.journal.object_name(w.id()).unwrap();
                let mut journal: serde_json::Value =
                    serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
                journal["execution"]["candidate"]["revision"] = "f".repeat(32).into();
                w.memory
                    .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            },
            Error::Journal(OperationError::Corrupt),
        ),
        (
            "an authority read error",
            none,
            // Skip one read: the snapshot below reads every object first.
            |w, _| {
                w.memory
                    .fault(Op::Get, "authority/authority.json", Fault::Before, 1, 1)
            },
            Error::Indeterminate,
        ),
    ]
}

/// DD-009 S5 review CR-S5-4: each row starts from an uncertain dispatch
/// (`Reconciling`, one CAS that did not land), changes one thing, and
/// `history` refuses with the exact error. It writes nothing and makes no
/// other CAS.
#[test]
fn phase_two_history_refuses_what_it_cannot_attribute() {
    for (name, before_reserve, change, error) in history_refusals() {
        let world = World::new();
        before_reserve(&world);
        world.at(At::Reconciling);
        let mut driver = world.driver();
        change(&world, &mut driver.adapter);
        let before = objects(&world);
        assert_eq!(driver.history(world.id()), Err(error), "{name}");
        assert_eq!(objects(&world), before, "{name}: history wrote");
        assert_eq!(world.count(), 1, "{name}");
    }
}

/// A newer reservation of the same target (`successor`) supersedes the
/// world's operation; its barrier retires every version read before it.
fn supersede(world: &World) {
    let (newer, adapter) = successor(world);
    Driver::recording(&world.journal, adapter)
        .reserve(&newer, "attempt-b")
        .unwrap();
}

/// `settle` of the world's operation returns `expected` and writes nothing:
/// no object, no CAS.
fn settles_unsealed(world: &World, expected: Result<TransferHistory, Error>, name: &str) {
    let before = objects(world);
    let dispatches = world.count();
    assert_eq!(world.driver().settle(world.id(), OWNER), expected, "{name}");
    assert_eq!(objects(world), before, "{name}: settle wrote");
    assert_eq!(world.count(), dispatches, "{name}: settle dispatched");
}

/// DD-009 decision 23(e), slice E (E2): a resumer's `settle` judges one read
/// of a dispatched operation's authority by G4 and seals `TransferPrepared`
/// only on an exact `Landed`: this operation's candidate under a version
/// its CAS was not conditioned on (here delivered late). Until then nothing
/// is sealed: the unretired version is `Indeterminate`, a record at E under
/// a retired version `Lost`, a later record other than the candidate
/// `Overtaken`, and every refusal of `history` refuses alike. A lost
/// exclusion proof stops the seal (the seal is `reconcile`'s, settling).
/// None of these writes, and no settlement issues a CAS or a barrier. The
/// seal records the observation it read, `reconcile` then reads it, and a
/// sealed record settles again with nothing written.
#[test]
fn dd009_e2_settle_seals_only_an_exact_g4_landed() {
    let world = World::new();
    world.at(At::Reconciling);
    settles_unsealed(&world, Err(Error::Indeterminate), "unretired");
    assert_eq!(world.status().phase, OperationPhase::Reconciling);

    let world = World::new();
    world.at(At::Reconciling);
    let mut other = retained_execution(&world).expected.unwrap().record;
    other.revision = "f".repeat(32);
    put_authority(&world, &other);
    settles_unsealed(&world, Ok(TransferHistory::Lost), "lost");

    let world = World::new();
    world.at(At::Reconciling);
    let mut later = retained_execution(&world).candidate.unwrap();
    later.revision = "f".repeat(32);
    put_authority(&world, &later);
    settles_unsealed(&world, Ok(TransferHistory::Overtaken), "overtaken");

    for (name, before_reserve, change, error) in history_refusals() {
        let world = World::new();
        before_reserve(&world);
        world.at(At::Reconciling);
        let mut driver = world.driver();
        change(&world, &mut driver.adapter);
        let before = objects(&world);
        assert_eq!(driver.settle(world.id(), OWNER), Err(error), "{name}");
        assert_eq!(objects(&world), before, "{name}: settle wrote");
        assert_eq!(world.count(), 1, "{name}");
    }

    let world = World::new();
    world.at(At::Reconciling);
    let candidate = retained_execution(&world).candidate.unwrap();
    put_authority(&world, &candidate);
    let mut driver = world.driver();
    driver.adapter.lose_proof_at = Some(1);
    let before = objects(&world);
    assert_eq!(
        driver.settle(world.id(), OWNER),
        Err(Error::MissingProof),
        "a lost proof"
    );
    assert_eq!(objects(&world), before, "a lost proof: settle wrote");

    let landed = world.adapter().store().read().unwrap();
    assert_eq!(
        world.driver().settle(world.id(), OWNER),
        Ok(TransferHistory::Landed)
    );
    let status = world.status();
    assert_eq!(status.phase, OperationPhase::TransferPrepared);
    assert!(!status.indeterminate);
    assert_eq!(
        status.terminal,
        Some(TerminalOutcome::TransferPrepared {
            record: Box::new((&candidate).into()),
            etag: landed.etag.clone(),
        })
    );
    assert_eq!(world.adapter().store().read().unwrap(), landed, "no write");
    assert_eq!(world.count(), 1, "settle dispatched");
    assert_eq!(world.driver().reconcile(world.id(), OWNER), Ok(status));
    settles_unsealed(&world, Ok(TransferHistory::Landed), "sealed");
}

/// DD-009 decision 23(e), slice E (E2): `settle` answers only the
/// operation's own reservation, and only while nothing supersedes its
/// claim. A newer reservation makes every dispatched or sealed answer
/// `Stale`, whatever the authority shows (only `history` settles such an
/// operation), and a foreign owner is refused before anything is read.
/// An operation that never dispatched settles `NotDispatched`, read-only.
/// Nothing here writes or dispatches.
#[test]
fn dd009_e2_settle_answers_only_the_current_reservation() {
    let rows = [
        (At::Reconciling, false, OperationPhase::Reconciling),
        (At::Reconciling, true, OperationPhase::Reconciling),
        (At::TransferPrepared, true, OperationPhase::TransferPrepared),
    ];
    for (at, landed, phase) in rows {
        let name = format!("{at:?}, landed: {landed}");
        let world = World::new();
        world.at(at);
        if landed && at == At::Reconciling {
            put_authority(&world, &retained_execution(&world).candidate.unwrap());
        }
        let before = objects(&world);
        assert_eq!(
            world.driver().settle(world.id(), "attempt-b"),
            Err(Error::Ownership),
            "{name}: foreign"
        );
        assert_eq!(objects(&world), before, "{name}: a foreign settle wrote");
        supersede(&world);
        settles_unsealed(&world, Err(Error::Stale), &name);
        assert_eq!(world.status().phase, phase, "{name}");
    }
    for at in [
        At::Reserved,
        At::ReportReady,
        At::Acknowledged,
        At::TransferPending,
    ] {
        let world = World::new();
        world.at(at);
        settles_unsealed(
            &world,
            Ok(TransferHistory::NotDispatched),
            &format!("{at:?}"),
        );
    }
    let world = World::new();
    let pending = world.pending();
    world
        .driver()
        .cancel(world.id(), OWNER, pending.operation_generation.0)
        .unwrap();
    settles_unsealed(&world, Ok(TransferHistory::NotDispatched), "cancelled");
    let world = World::new();
    settles_unsealed(&world, Ok(TransferHistory::NotDispatched), "accepted");
}
