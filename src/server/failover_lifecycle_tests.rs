//! DD-009 S5 prefix: the lifecycle coordinator (`failover_lifecycle.rs`),
//! driven over the phase-two recording fixture.

use std::{sync::Mutex, time::Duration};

use super::super::lifecycle::{
    LifecycleSlots, Managed, Owned, Owner, Slot, SlotUnavailable, Suffix, TransferReceipt, own,
};
use super::*;
use crate::server::{
    auto_failover::{Actions, PolicyStore, Probe, Supervisor, Tick},
    control_state::{Edit, Objects, Route, Snapshot as ControlState},
    credentials,
    failover::{FailoverAck, NoManagedTargets, Profile, ProfileUnavailable},
    tenant_provisioning::{
        ActuatorStopped, NonFenceEvidence, Operations,
        guard::{OwnerTransfer, State},
    },
    tenants,
};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const LIFECYCLE: &str = "00112233445566778899aabbccddeeff";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const ATTEMPT_B: &str = "attempt-b";
const OPS: &str = "ops";
const PREFIX: &str = "authority/";

/// The integrator's slot port, shared so a test can move the slot while an
/// operation runs.
#[derive(Clone)]
struct Slots(Arc<Mutex<Result<Option<Slot>, SlotUnavailable>>>);

impl Slots {
    fn set(&self, slot: Result<Option<Slot>, SlotUnavailable>) {
        *self.0.lock().unwrap() = slot;
    }

    fn edit(&self, edit: impl FnOnce(&mut Slot)) {
        if let Ok(Some(slot)) = &mut *self.0.lock().unwrap() {
            edit(slot);
        }
    }

    fn get(&self) -> Result<Option<Slot>, SlotUnavailable> {
        self.0.lock().unwrap().clone()
    }
}

impl LifecycleSlots for Slots {
    /// Whatever the integrator holds, whichever tenant is asked for: the
    /// coordinator checks the holder's tenant itself.
    fn slot(&self, _: &str) -> Result<Option<Slot>, SlotUnavailable> {
        self.get()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Reserve,
    Report,
    Acknowledge,
    Prepare,
    Dispatch,
    Cancel,
}

/// A managed DD-009 target: the phase-two world, the lifecycle operations
/// journal (`ops/`) and the tenant's slot, held by `LIFECYCLE`.
struct Lab {
    world: World,
    slots: Slots,
}

impl Lab {
    fn new() -> Self {
        let world = World::new();
        let slot = Slot {
            tenant: TENANT.into(),
            operation_id: LIFECYCLE.into(),
            target: world.accepted.intent.intent.target.clone(),
            guard_bound: None,
            cancellation_requested: false,
        };
        Self {
            world,
            slots: Slots(Arc::new(Mutex::new(Ok(Some(slot))))),
        }
    }

    fn id(&self) -> &str {
        self.world.id()
    }

    fn operations(&self) -> Operations {
        Operations::new(self.world.memory.clone(), OPS)
    }

    fn guards(&self) -> Guards {
        Guards::new(self.world.memory.clone(), PREFIX)
    }

    /// The guard's state and holder.
    fn guard(&self) -> Option<(State, String)> {
        let guard = self.guards().current().unwrap()?;
        Some((guard.state, guard.operation_id))
    }

    /// Step 1 for `attempt`.
    fn own(&self, attempt: &str, prior: Option<&ActuatorStopped>) -> Result<Owned, Error> {
        self.own_target(
            attempt,
            prior,
            self.world.accepted.intent.intent.target.clone(),
        )
    }

    /// Step 1 for `attempt` on `target`.
    fn own_target(
        &self,
        attempt: &str,
        prior: Option<&ActuatorStopped>,
        target: TargetBinding,
    ) -> Result<Owned, Error> {
        let owner = Owner {
            tenant: TENANT.into(),
            operation_id: LIFECYCLE.into(),
            attempt: attempt.into(),
            target,
        };
        own(
            &self.slots,
            &self.operations(),
            self.world.memory.clone(),
            owner,
            prior,
        )
    }

    /// `owned`'s phase-two driver over the managed adapter, its inner
    /// recording adapter adjusted by `configure`.
    fn driver_with(
        &self,
        owned: &Owned,
        configure: impl FnOnce(&mut RecordingAdapter),
    ) -> Driver<'_, Managed<RecordingAdapter, Slots>> {
        let mut inner = self.world.adapter();
        inner.reservation.tenant = TENANT.into();
        inner.reservation.owner = owned.owner().operation_id.clone();
        configure(&mut inner);
        let managed = Managed::new(
            inner,
            self.slots.clone(),
            self.operations(),
            self.world.memory.clone(),
            owned.clone(),
        );
        Driver::recording(&self.world.journal, managed)
    }

    fn driver(&self, owned: &Owned) -> Driver<'_, Managed<RecordingAdapter, Slots>> {
        self.driver_with(owned, |_| {})
    }

    /// Drives `owned`'s operation to just before `step`. The phase-two
    /// owner is the lifecycle operation, whichever attempt acts.
    fn before(&self, owned: &Owned, step: Step) -> Status {
        if step == Step::Reserve {
            return self.world.status();
        }
        let mut driver = self.driver(owned);
        let reserved = driver.reserve(&self.world.accepted, LIFECYCLE).unwrap();
        if step == Step::Report {
            return reserved;
        }
        let ready = driver.publish_report(self.id(), LIFECYCLE, 2).unwrap();
        if step == Step::Acknowledge {
            return ready;
        }
        let acknowledged = driver
            .acknowledge(self.id(), LIFECYCLE, acknowledgement(&ready))
            .unwrap();
        if step == Step::Prepare {
            return acknowledged;
        }
        driver
            .prepare(self.id(), LIFECYCLE, acknowledged.operation_generation.0)
            .unwrap()
    }

    /// One acting transition of `owned`'s operation from `status`.
    fn act(&self, owned: &Owned, step: Step, status: &Status) -> Result<Status, Error> {
        let generation = status.operation_generation.0;
        let mut driver = self.driver(owned);
        match step {
            Step::Reserve => driver.reserve(&self.world.accepted, LIFECYCLE),
            Step::Report => driver.publish_report(self.id(), LIFECYCLE, generation),
            Step::Acknowledge => driver.acknowledge(self.id(), LIFECYCLE, acknowledgement(status)),
            Step::Prepare => driver.prepare(self.id(), LIFECYCLE, generation),
            Step::Dispatch => driver.dispatch(self.id(), LIFECYCLE, generation),
            Step::Cancel => driver.cancel(self.id(), LIFECYCLE, generation),
        }
    }

    /// No reservation claim has been published.
    fn unreserved(&self) -> bool {
        !self
            .world
            .memory
            .names()
            .iter()
            .any(|name| name.contains("failover-reservations"))
    }
}

/// The automatic supervisor's writer: ready once, then down. Fences and
/// promotions are counted and would succeed.
#[derive(Default)]
struct Writer {
    probes: AtomicUsize,
    fences: AtomicUsize,
    promotes: AtomicUsize,
}

impl Actions for &Writer {
    fn probe(&self, _: &Record) -> Probe {
        if self.probes.fetch_add(1, Ordering::SeqCst) == 0 {
            Probe::Ready
        } else {
            Probe::Down
        }
    }

    fn fence(&self, _: &Record) -> Result<u64, String> {
        self.fences.fetch_add(1, Ordering::SeqCst);
        Ok(0)
    }

    fn promote(&self, _: &Record, _: u64) -> Result<bool, String> {
        self.promotes.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}

/// DD-009 S5 G1/T1, coordinator part: step 1 needs the tenant's global
/// lifecycle slot held by exactly this lifecycle operation, on exactly this
/// target (store, prefix and lifecycle generation), with no cancellation
/// requested. Each refusal comes before step 1 writes anything: no
/// operation claim, guard, reservation, barrier or CAS. Past the slot, an
/// operation journal held by another attempt (no stop proof) or a guard
/// that moved past the slot's bound version still refuses before any
/// phase-two effect.
#[test]
fn dd009_lifecycle_owner_must_be_exact_before_any_effect() {
    type Setup = fn(&Lab);
    let cases: [(&str, Setup, &str); 8] = [
        (
            "no slot",
            |lab| lab.slots.set(Ok(None)),
            "lifecycle_slot_not_held",
        ),
        (
            "unreadable slot",
            |lab| lab.slots.set(Err(SlotUnavailable)),
            "lifecycle_slot_unavailable",
        ),
        (
            "another tenant",
            |lab| lab.slots.edit(|slot| slot.tenant = OTHER.into()),
            "lifecycle_slot_foreign",
        ),
        (
            "another operation",
            |lab| lab.slots.edit(|slot| slot.operation_id = OTHER.into()),
            "lifecycle_slot_foreign",
        ),
        (
            "another target store",
            |lab| {
                lab.slots
                    .edit(|slot| slot.target.authority_store_id.push_str("-other"))
            },
            "lifecycle_target_mismatch",
        ),
        (
            "another target prefix",
            |lab| {
                lab.slots
                    .edit(|slot| slot.target.authority_prefix = "other/".into())
            },
            "lifecycle_target_mismatch",
        ),
        (
            "another lifecycle generation",
            |lab| {
                lab.slots
                    .edit(|slot| slot.target.lifecycle_generation = 8u64.into())
            },
            "lifecycle_target_mismatch",
        ),
        (
            "cancellation requested",
            |lab| lab.slots.edit(|slot| slot.cancellation_requested = true),
            "lifecycle_cancellation_requested",
        ),
    ];
    let mut wrong = Vec::new();
    for (case, setup, code) in cases {
        let lab = Lab::new();
        setup(&lab);
        let before = objects(&lab.world);
        let got = lab.own(OWNER, None).err();
        if got != Some(Error::Lifecycle(code)) {
            wrong.push(format!("{case}: got {got:?}, want {code}"));
        }
        if objects(&lab.world) != before {
            wrong.push(format!("{case}: step 1 wrote"));
        }
    }

    // Past the slot: another attempt holds the operation journal.
    let lab = Lab::new();
    lab.operations().claim(LIFECYCLE, ATTEMPT_B, None).unwrap();
    let before = objects(&lab.world);
    let got = lab.own(OWNER, None).err();
    if got != Some(Error::Lifecycle("actuator_fence_unproven")) {
        wrong.push(format!("another attempt: got {got:?}"));
    }
    if objects(&lab.world) != before {
        wrong.push("another attempt: step 1 wrote".into());
    }

    // Past the slot: the guard moved past the version the slot is bound to.
    let lab = Lab::new();
    lab.guards().hold(TENANT, OTHER).unwrap();
    lab.guards().release(TENANT, OTHER).unwrap();
    let guard = lab.guards().version().unwrap();
    let authority = lab.world.adapter().store().read().unwrap();
    let got = lab.own(OWNER, None).err();
    if got != Some(Error::Lifecycle("lifecycle_guard_conflict")) {
        wrong.push(format!("moved guard: got {got:?}"));
    }
    if lab.guards().version().unwrap() != guard
        || lab.world.adapter().store().read().unwrap() != authority
        || !lab.unreserved()
    {
        wrong.push("moved guard: the guard, the authority or a claim changed".into());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 S5 G1/G3: every acting transition of a managed operation
/// re-checks its lifecycle owner, reserve, acknowledge and cancel included:
/// the slot (released, unreadable, taken by another operation, cancellation
/// requested), the actuator fence (another attempt took the operation
/// over) and the guard (released). A refusal writes nothing and dispatches
/// nothing. A cancellation request still lets the operation cancel.
#[test]
fn dd009_every_managed_transition_rechecks_the_lifecycle_owner() {
    type Tamper = fn(&Lab);
    let tampers: [(&str, Tamper, &str); 6] = [
        (
            "slot released",
            |lab| lab.slots.set(Ok(None)),
            "lifecycle_slot_not_held",
        ),
        (
            "slot unreadable",
            |lab| lab.slots.set(Err(SlotUnavailable)),
            "lifecycle_slot_unavailable",
        ),
        (
            "slot taken by another operation",
            |lab| lab.slots.edit(|slot| slot.operation_id = OTHER.into()),
            "lifecycle_slot_foreign",
        ),
        (
            "cancellation requested",
            |lab| lab.slots.edit(|slot| slot.cancellation_requested = true),
            "lifecycle_cancellation_requested",
        ),
        (
            "taken over by another attempt",
            |lab| {
                let stopped = ActuatorStopped::proven_for_test(OWNER, 1);
                lab.operations()
                    .claim(LIFECYCLE, ATTEMPT_B, Some(&stopped))
                    .unwrap();
            },
            "actuator_fence_stale",
        ),
        (
            "guard released",
            |lab| {
                lab.guards().release(TENANT, LIFECYCLE).unwrap();
            },
            "operation_terminal",
        ),
    ];
    let mut wrong = Vec::new();
    for step in [
        Step::Reserve,
        Step::Report,
        Step::Acknowledge,
        Step::Prepare,
        Step::Dispatch,
        Step::Cancel,
    ] {
        for (case, tamper, code) in tampers {
            let lab = Lab::new();
            let owned = lab.own(OWNER, None).unwrap();
            let status = lab.before(&owned, step);
            tamper(&lab);
            let before = objects(&lab.world);
            let want = if step == Step::Cancel && case == "cancellation requested" {
                Ok(OperationPhase::Cancelled)
            } else {
                Err(Error::Lifecycle(code))
            };
            let got = lab.act(&owned, step, &status).map(|status| status.phase);
            if got != want {
                wrong.push(format!("{step:?}, {case}: got {got:?}, want {want:?}"));
            }
            if want.is_err() && objects(&lab.world) != before {
                wrong.push(format!("{step:?}, {case}: a refused transition wrote"));
            }
            if lab.world.count() != 0 {
                wrong.push(format!("{step:?}, {case}: dispatched"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 S5: a managed adapter drives only its own lifecycle operation's
/// phase-two journal, although the slot, the fence and the guard are all
/// this operation's. Reserving for any other phase-two owner is refused
/// before anything is written. So are acknowledging, cancelling or
/// reporting a journal reserved on the target by another owner, for
/// another tenant, or by this very operation at an earlier lifecycle
/// generation (its own stale journal after it moved on to generation 8).
#[test]
fn dd009_a_managed_adapter_drives_only_its_own_operation() {
    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let before = objects(&lab.world);
    for owner in [OWNER, OTHER] {
        assert_eq!(
            lab.driver(&owned).reserve(&lab.world.accepted, owner).err(),
            Some(Error::Ownership),
            "{owner}"
        );
    }
    assert_eq!(objects(&lab.world), before, "a foreign reservation wrote");
    assert!(lab.unreserved());

    for (case, owner, tenant, generation) in [
        ("another phase-two owner", OWNER, TENANT, 7u64),
        ("another tenant", LIFECYCLE, "tenant-a", 7),
        ("an earlier lifecycle generation", LIFECYCLE, TENANT, 8),
    ] {
        let lab = Lab::new();
        let mut adapter = lab.world.adapter();
        adapter.reservation.owner = owner.into();
        adapter.reservation.tenant = tenant.into();
        let mut plain = Driver::recording(&lab.world.journal, adapter);
        plain.reserve(&lab.world.accepted, owner).unwrap();
        let ready = plain.publish_report(lab.id(), owner, 2).unwrap();
        let mut target = lab.world.accepted.intent.intent.target.clone();
        target.lifecycle_generation = generation.into();
        lab.slots.edit(|slot| slot.target = target.clone());
        let owned = lab.own_target(OWNER, None, target).unwrap();
        let before = objects(&lab.world);
        let mut managed = lab.driver(&owned);
        let generation = ready.operation_generation.0;
        let got = [
            managed
                .acknowledge(lab.id(), owner, acknowledgement(&ready))
                .err(),
            managed.cancel(lab.id(), owner, generation).err(),
            managed.publish_report(lab.id(), owner, generation).err(),
        ];
        assert_eq!(
            got,
            [
                Some(Error::Ownership),
                Some(Error::Ownership),
                Some(Error::Binding)
            ],
            "{case}"
        );
        assert_eq!(
            objects(&lab.world),
            before,
            "{case}: a foreign journal moved"
        );
        assert_eq!(
            lab.world.status().phase,
            OperationPhase::ReportReady,
            "{case}"
        );
    }
}

/// DD-009 S5 G2/T3, composed: the holder pauses just before its own
/// transfer CAS while every other path tries the same target: the legacy
/// manual transfer (unclassified, and classified managed), the automatic
/// supervisor at its threshold, and another lifecycle operation with a
/// fence of its own. All are refused, and the guard is still held by the
/// holder: it was never released to transfer. Then the holder's CAS lands.
#[test]
fn dd009_the_holder_transfers_while_every_other_path_is_refused() {
    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    let memory = lab.world.memory.clone();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    lab.world
        .memory
        .hook(Op::Put, "authority/authority.json", move || {
            let store = AuthorityStore::new(memory.clone(), PREFIX.into());
            let mut log = log.lock().unwrap();
            let report = failover::build_report(&store, None, None).unwrap();
            let ack = FailoverAck {
                report_id: report.report_id.clone(),
                expected_epoch: report.epoch,
                expected_revision: report.revision.clone(),
                old_replicas: 0,
            };
            log.push((
                "manual",
                failover::execute(&store, &report, &ack)
                    .err()
                    .map(|error| error.code()),
            ));
            let managed = Ok::<_, ProfileUnavailable>(Profile::Managed);
            log.push((
                "manual, classified managed",
                failover::admit_shortcut(&managed, &store)
                    .err()
                    .map(|error| error.code()),
            ));
            PolicyStore::new(memory.clone(), PREFIX.into())
                .set(true, None, "test", 1)
                .unwrap();
            let writer = Writer::default();
            let mut supervisor = Supervisor::new(
                memory.clone(),
                PREFIX.into(),
                1,
                &writer,
                Box::new(NoManagedTargets),
            );
            let ticks = (supervisor.tick(), supervisor.tick());
            let fenced =
                writer.fences.load(Ordering::SeqCst) + writer.promotes.load(Ordering::SeqCst);
            log.push((
                "automatic",
                match ticks {
                    (Tick::Healthy, Tick::Held(code)) if fenced == 0 => Some(code),
                    _ => None,
                },
            ));
            let operations = Operations::new(memory.clone(), OPS);
            let fence = operations.claim(OTHER, ATTEMPT_B, None).unwrap();
            let guards = Guards::new(memory.clone(), PREFIX);
            let foreign = OwnerTransfer {
                target: PREFIX,
                tenant: TENANT,
                operation_id: OTHER,
                fence: &fence,
            };
            log.push((
                "another lifecycle operation",
                guards
                    .check_owner_transfer(&operations, &foreign)
                    .err()
                    .map(|error| error.code),
            ));
            let guard = guards.current().unwrap().unwrap();
            log.push((
                "guard",
                (guard.state == State::Held && guard.operation_id == LIFECYCLE)
                    .then_some("held by the holder"),
            ));
        });
    let dispatched =
        lab.driver(&owned)
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("manual", Some("lifecycle_reserved")),
            (
                "manual, classified managed",
                Some("failover_managed_target")
            ),
            ("automatic", Some("lifecycle_reserved")),
            ("another lifecycle operation", Some("lifecycle_guard_held")),
            ("guard", Some("held by the holder")),
        ]
    );
    assert_eq!(
        dispatched.map(|status| status.phase),
        Ok(OperationPhase::TransferPrepared)
    );
    assert_eq!(lab.world.count(), 1);
    let receipt = lab.driver(&owned).transferred(lab.id()).unwrap();
    assert_eq!(receipt.record().epoch, lab.world.initial.epoch + 1);
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
}

/// DD-009 S5 G2/T3: a retained fence is refused once another attempt took
/// the operation over, even after the first attempt took it back (A/1, then
/// B/2, then A/3). Only the current fence acts, without any guard release,
/// and a retained fence gets no transfer receipt. A takeover continues the
/// same journal: B/4, with proof that A/3 stopped, gets the receipt of
/// A/3's T without running T again.
#[test]
fn dd009_a_retained_fence_is_refused_after_a_takeover_and_back() {
    let lab = Lab::new();
    let a1 = lab.own(OWNER, None).unwrap();
    let stopped_a1 = ActuatorStopped::proven_for_test(OWNER, 1);
    let b2 = lab.own(ATTEMPT_B, Some(&stopped_a1)).unwrap();
    let stopped_b2 = ActuatorStopped::proven_for_test(ATTEMPT_B, 2);
    let a3 = lab.own(OWNER, Some(&stopped_b2)).unwrap();
    assert_eq!(
        [a1.fence().epoch, b2.fence().epoch, a3.fence().epoch],
        [1, 2, 3]
    );
    let before = objects(&lab.world);
    for (case, owned) in [("A/1", &a1), ("B/2", &b2)] {
        assert_eq!(
            lab.driver(owned)
                .reserve(&lab.world.accepted, LIFECYCLE)
                .err(),
            Some(Error::Lifecycle("actuator_fence_stale")),
            "{case}"
        );
    }
    assert_eq!(objects(&lab.world), before, "a retained fence wrote");
    let pending = lab.before(&a3, Step::Dispatch);
    let done = lab
        .driver(&a3)
        .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
        .unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    assert_eq!(
        lab.driver(&a1).transferred(lab.id()).err(),
        Some(Error::Lifecycle("actuator_fence_stale"))
    );
    let receipt = lab.driver(&a3).transferred(lab.id()).unwrap();
    assert_eq!(receipt.record().epoch, lab.world.initial.epoch + 1);
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));

    let stopped_a3 = ActuatorStopped::proven_for_test(OWNER, 3);
    let b4 = lab.own(ATTEMPT_B, Some(&stopped_a3)).unwrap();
    assert_eq!(b4.fence().epoch, 4);
    assert_eq!(lab.driver(&b4).transferred(lab.id()), Ok(receipt));
    assert_eq!(lab.world.count(), 1, "T ran again");
    assert_eq!(
        lab.driver(&a3).transferred(lab.id()).err(),
        Some(Error::Lifecycle("actuator_fence_stale"))
    );
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
}

/// DD-009 S5 G6/T8: step 6's receipt is a T receipt only. After it, and
/// after the suffix (steps 7-10) fails and later succeeds, the slot, the
/// guard and the lifecycle operation journal are as they were: nothing
/// here releases them or records lifecycle success. Every retry reads the
/// same receipt, and T never runs again, including when the receipt could
/// not be sealed at first.
#[test]
fn dd009_a_transfer_receipt_is_not_lifecycle_success() {
    struct Flaky {
        failures: usize,
        receipts: Vec<TransferReceipt>,
    }
    impl Suffix for Flaky {
        fn after_transfer(&mut self, receipt: &TransferReceipt) -> Result<(), Error> {
            self.receipts.push(receipt.clone());
            if self.failures == 0 {
                return Ok(());
            }
            self.failures -= 1;
            Err(Error::Indeterminate)
        }
    }
    for sealed in [true, false] {
        let lab = Lab::new();
        let owned = lab.own(OWNER, None).unwrap();
        let pending = lab.before(&owned, Step::Dispatch);
        let dispatched = lab
            .driver_with(&owned, |inner| {
                if !sealed {
                    inner.lose_proof_at = Some(3);
                }
            })
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0);
        let want = if sealed {
            Ok(OperationPhase::TransferPrepared)
        } else {
            Err(Error::MissingProof)
        };
        assert_eq!(dispatched.map(|status| status.phase), want);
        assert_eq!(lab.world.count(), 1);
        let slot = lab.slots.get();
        let guard = lab.guards().version().unwrap();
        let mut suffix = Flaky {
            failures: 2,
            receipts: Vec::new(),
        };
        for want in [Err(Error::Indeterminate), Err(Error::Indeterminate), Ok(())] {
            assert_eq!(
                lab.driver(&owned).after_transfer(lab.id(), &mut suffix),
                want,
                "sealed: {sealed}"
            );
            assert_eq!(lab.world.count(), 1, "sealed: {sealed}: T ran again");
            assert_eq!(lab.world.status().phase, OperationPhase::TransferPrepared);
            assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
            assert_eq!(lab.guards().version().unwrap(), guard, "the guard moved");
            assert_eq!(lab.slots.get(), slot, "the slot moved");
            lab.operations().holds(LIFECYCLE, owned.fence()).unwrap();
        }
        let first = &suffix.receipts[0];
        assert_eq!(suffix.receipts.len(), 3);
        assert!(suffix.receipts.iter().all(|receipt| receipt == first));
        assert_eq!(first.operation_id(), lab.id());
        assert_eq!(first.record().epoch, lab.world.initial.epoch + 1);
        assert_eq!(first.record().base, lab.world.initial.head);
        assert_eq!(first.record().writer_id, None);
    }
}

/// DD-009 S5 (FR-006): a cancellation requested while T is in flight never
/// blocks settling its exact outcome. The request lands after the
/// dispatch's last check and before its CAS, so T lands. The holder still
/// seals `TransferPrepared` and reads the receipt, but nothing past T runs:
/// the suffix is refused `lifecycle_cancellation_requested` and never
/// called, T runs once, and the slot and the guard stay as they were. A
/// request that lands once the dispatch is journaled but before its last
/// check stops T: the dispatch is new work, and its ticket is consumed
/// like a lost proof.
#[test]
fn dd009_a_requested_cancellation_still_settles_a_landed_transfer() {
    struct Counted(usize);
    impl Suffix for Counted {
        fn after_transfer(&mut self, _: &TransferReceipt) -> Result<(), Error> {
            self.0 += 1;
            Ok(())
        }
    }
    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    let slots = lab.slots.clone();
    lab.world
        .memory
        .hook(Op::Put, "authority/authority.json", move || {
            slots.edit(|slot| slot.cancellation_requested = true);
        });
    let dispatched =
        lab.driver(&owned)
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0);
    assert_eq!(
        dispatched.map(|status| status.phase),
        Ok(OperationPhase::TransferPrepared)
    );
    assert_eq!(lab.world.count(), 1);
    let receipt = lab.driver(&owned).transferred(lab.id()).unwrap();
    assert_eq!(receipt.record().epoch, lab.world.initial.epoch + 1);
    let guard = lab.guards().version().unwrap();
    let mut suffix = Counted(0);
    assert_eq!(
        lab.driver(&owned).after_transfer(lab.id(), &mut suffix),
        Err(Error::Lifecycle("lifecycle_cancellation_requested"))
    );
    assert_eq!(suffix.0, 0, "the suffix ran under a cancellation request");
    assert_eq!(lab.world.count(), 1, "T ran again");
    assert_eq!(lab.guards().version().unwrap(), guard, "the guard moved");
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
    assert!(lab.slots.get().unwrap().unwrap().cancellation_requested);

    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    let slots = lab.slots.clone();
    lab.world
        .memory
        .hook(Op::Put, "failover-operations/", move || {
            slots.edit(|slot| slot.cancellation_requested = true);
        });
    assert_eq!(
        lab.driver(&owned)
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
            .map(|status| status.phase),
        Err(Error::Lifecycle("lifecycle_cancellation_requested"))
    );
    assert_eq!(lab.world.count(), 0, "T ran after the cancellation request");
    assert_eq!(lab.world.status().phase, OperationPhase::Reconciling);
}

/// DD-009 S5 (with G9): after T, nothing rolls back or replays it.
/// Cancelling the transferred operation, replaying its reservation,
/// dispatching it again and an authority CAS back to the pre-transfer
/// version are each refused. Steps 1-6 write no route; once step 9 has
/// published the route at E+1, restoring the pre-transfer route at E is
/// refused too, through the admin directory edit and any other
/// control-state update alike (G9, 409 `route_epoch_regression`). None of
/// these changes anything: every object keeps its bytes and version, and T
/// ran once.
#[test]
fn dd009_a_post_transfer_rollback_is_refused_and_changes_nothing() {
    let lab = Lab::new();
    // The tenant's route at E, published while the old writer served it.
    let control = Objects::new(lab.world.memory.clone(), "control/state.json");
    let (credentials, _) = credentials::tests::issued(&[], 0);
    let tenants = tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)]);
    let epoch = lab.world.initial.epoch;
    let mut route = Route::dedicated_for_test(TENANT, epoch);
    route.lineage = 0x0123_4567_89ab_cdef;
    control
        .create(
            ControlState::import(&credentials, Some(&tenants))
                .unwrap()
                .with_directory(vec![route.clone()]),
            1,
        )
        .unwrap();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    let (name, old_bytes, old_version) = objects(&lab.world)
        .into_iter()
        .find(|(name, ..)| name == "authority/authority.json")
        .unwrap();
    let done = lab
        .driver(&owned)
        .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
        .unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    // Step 9 (S3, after this prefix) publishes the route at E+1.
    route.epoch = Some(epoch + 1);
    control
        .update(2, |s| Ok(s.clone().with_directory(vec![route.clone()])))
        .unwrap();
    let generation = done.operation_generation.0;
    let before = objects(&lab.world);
    let mut driver = lab.driver(&owned);
    assert_eq!(
        [
            driver.cancel(lab.id(), LIFECYCLE, generation).err(),
            driver.reserve(&lab.world.accepted, LIFECYCLE).err(),
            driver.dispatch(lab.id(), LIFECYCLE, generation).err(),
        ],
        [
            Some(Error::Indeterminate),
            Some(Error::Conflict),
            Some(Error::Indeterminate),
        ]
    );
    assert!(matches!(
        lab.world
            .memory
            .put(&name, &old_bytes, Cond::Match(&old_version)),
        Err(StoreError::Conflict)
    ));
    route.epoch = Some(epoch);
    for (path, rollback) in [
        (
            "directory edit",
            control.apply(
                3,
                &Edit::Directory,
                Some(std::slice::from_ref(&route)),
                None,
            ),
        ),
        (
            "update",
            control.update(3, |s| Ok(s.clone().with_directory(vec![route.clone()]))),
        ),
    ] {
        let error = rollback
            .err()
            .unwrap_or_else(|| panic!("{path}: a route rollback to E was published"));
        assert_eq!(
            (error.status.as_u16(), error.code),
            (409, "route_epoch_regression"),
            "{path}"
        );
    }
    assert_eq!(objects(&lab.world), before, "a rollback changed something");
    assert_eq!(lab.world.count(), 1, "T ran again");
    assert_eq!(lab.world.status().phase, OperationPhase::TransferPrepared);
}

/// DD-009 S5 T14 (prefix part): lifecycle ownership is never a safety
/// proof. With the slot, the fence and the guard all the owner's, each
/// missing, partial or expired proof still refuses before the report, and
/// a proof lost after the dispatch is journaled still refuses before T.
/// Platform stop states, a fence and elapsed time never prove that an
/// actuator stopped, so another attempt cannot take over on them.
#[test]
fn dd009_lifecycle_ownership_is_never_a_safety_proof() {
    for (case, omit) in [
        ("no exclusion", Omit::Exclusion),
        ("no prior inventory", Omit::PriorInventory),
        ("no stop proof", Omit::Stopped),
        ("expired stop proof", Omit::StaleStop),
        ("pending prior admission", Omit::PriorPending),
        ("unknown prior admission", Omit::PriorUnknown),
        ("unexcluded mutator", Omit::UnexcludedMutator),
    ] {
        let lab = Lab::new();
        let owned = lab.own(OWNER, None).unwrap();
        let mut driver = lab.driver_with(&owned, |inner| inner.omit = omit);
        driver.reserve(&lab.world.accepted, LIFECYCLE).unwrap();
        assert_eq!(
            driver.publish_report(lab.id(), LIFECYCLE, 2),
            Err(Error::MissingProof),
            "{case}"
        );
        assert_eq!(lab.world.status().phase, OperationPhase::Reserved, "{case}");
    }

    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    assert_eq!(
        lab.driver_with(&owned, |inner| inner.lose_proof_at = Some(2))
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0),
        Err(Error::MissingProof)
    );
    assert_eq!(lab.world.count(), 0, "T ran without its proofs");
    assert_eq!(
        lab.world.adapter().store().read().unwrap().record,
        lab.world.initial
    );

    let evidence = [
        NonFenceEvidence::StoppedStatus,
        NonFenceEvidence::ExecutionDeleted,
        NonFenceEvidence::PodDeleted,
        NonFenceEvidence::IdentityDeleted,
        NonFenceEvidence::RoleDeleted,
        NonFenceEvidence::Elapsed(Duration::from_secs(365 * 24 * 60 * 60)),
    ];
    assert_eq!(
        ActuatorStopped::from_evidence(owned.fence(), &evidence)
            .err()
            .map(|error| error.code),
        Some("actuator_fence_unproven")
    );
    let before = objects(&lab.world);
    assert_eq!(
        lab.own(ATTEMPT_B, None).err(),
        Some(Error::Lifecycle("actuator_fence_unproven"))
    );
    assert_eq!(objects(&lab.world), before);
}
