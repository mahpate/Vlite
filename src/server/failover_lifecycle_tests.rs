//! DD-009 S5 prefix: the lifecycle coordinator (`failover_lifecycle.rs`),
//! driven over the phase-two recording fixture.

use std::{sync::Mutex, time::Duration};

use super::super::lifecycle::{
    AuthorityAdapter, LifecycleSlots, Managed, Owned, Owner, Slot, SlotUnavailable, Suffix,
    TransferReceipt, own,
    resume::Settler,
    suffix::{SuffixPending, SuffixResult},
};
use super::*;
use crate::server::{
    ApiError,
    authority::WriterProfile,
    auto_failover::{Actions, PolicyStore, Probe, Supervisor, Tick},
    control_state::{Edit, Objects, OperationKind, Route, Snapshot as ControlState},
    credentials,
    failover::{FailoverAck, NoManagedTargets, Profile, ProfileUnavailable},
    tenant_provisioning::{
        ActuatorStopped, Binding, Deployments, NonFenceEvidence, Operations,
        guard::{OwnerTransfer, Refusal, State},
    },
    tenants,
};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const LIFECYCLE: &str = "00112233445566778899aabbccddeeff";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const ATTEMPT_B: &str = "attempt-b";
const OPS: &str = "ops";
const PREFIX: &str = "authority/";
/// CR-S5-L1: the control-state object of the production slot port, beside
/// the operation records at `OPS`, as `Deployments` holds them.
const CONTROL: &str = "control/state.json";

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

    /// Edits the target the holder bound.
    fn edit_target(&self, edit: impl FnOnce(&mut TargetBinding)) {
        self.edit(|slot| edit(slot.target.as_mut().unwrap()));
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
/// journal (`ops/`) and the tenant's slot, held by `LIFECYCLE`. The
/// `deployments` over the same store serve the production slot port
/// (`Deployments::slots`), which reads the control state at `CONTROL`.
struct Lab {
    world: World,
    slots: Slots,
    deployments: Deployments,
}

impl Lab {
    fn new() -> Self {
        let world = World::new();
        let slot = Slot {
            tenant: TENANT.into(),
            operation_id: LIFECYCLE.into(),
            target: Some(world.accepted.intent.intent.target.clone()),
            guard_bound: None,
            cancellation_requested: false,
        };
        let deployments = Deployments::new(world.memory.clone(), CONTROL, OPS);
        Self {
            world,
            slots: Slots(Arc::new(Mutex::new(Ok(Some(slot))))),
            deployments,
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
        self.driver_over(owned, self.slots.clone(), configure)
    }

    /// [`Self::driver_with`] over the slot port `slots`.
    fn driver_over<S: LifecycleSlots>(
        &self,
        owned: &Owned,
        slots: S,
        configure: impl FnOnce(&mut RecordingAdapter),
    ) -> Driver<'_, Managed<RecordingAdapter, S>> {
        let mut inner = self.world.adapter();
        inner.reservation.tenant = TENANT.into();
        inner.reservation.owner = owned.owner().operation_id.clone();
        configure(&mut inner);
        let managed = Managed::new(
            inner,
            slots,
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
/// requested. A holder that bound no target refuses too (CR-S5-L1). Each
/// refusal comes before step 1 writes anything: no operation claim, guard,
/// reservation, barrier or CAS. Past the slot, an operation journal held
/// by another attempt (no stop proof) or a guard that moved past the
/// slot's bound version still refuses before any phase-two effect.
#[test]
fn dd009_lifecycle_owner_must_be_exact_before_any_effect() {
    type Setup = fn(&Lab);
    let cases: [(&str, Setup, &str); 9] = [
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
            "no target bound",
            |lab| lab.slots.edit(|slot| slot.target = None),
            "lifecycle_target_mismatch",
        ),
        (
            "another target store",
            |lab| {
                lab.slots
                    .edit_target(|target| target.authority_store_id.push_str("-other"))
            },
            "lifecycle_target_mismatch",
        ),
        (
            "another target prefix",
            |lab| {
                lab.slots
                    .edit_target(|target| target.authority_prefix = "other/".into())
            },
            "lifecycle_target_mismatch",
        ),
        (
            "another lifecycle generation",
            |lab| {
                lab.slots
                    .edit_target(|target| target.lifecycle_generation = 8u64.into())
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
        lab.slots.edit(|slot| slot.target = Some(target.clone()));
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

/// What a test suffix reports when it does not fail: pending, never a unit
/// success (slice E0).
fn suffix_pending() -> SuffixResult {
    SuffixResult::Pending(SuffixPending {
        reason: "test_suffix_pending",
    })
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
        fn after_transfer(&mut self, receipt: &TransferReceipt) -> Result<SuffixResult, Error> {
            self.receipts.push(receipt.clone());
            if self.failures == 0 {
                return Ok(suffix_pending());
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
        for want in [
            Err(Error::Indeterminate),
            Err(Error::Indeterminate),
            Ok(suffix_pending()),
        ] {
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
        fn after_transfer(&mut self, _: &TransferReceipt) -> Result<SuffixResult, Error> {
            self.0 += 1;
            Ok(suffix_pending())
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

// ------------------------------------------- CR-S5-L1: the production slot port

/// The request digest of every reservation these tests publish.
fn request_digest() -> String {
    "ab".repeat(32)
}

/// `operation`'s slot once released, as provisioning seals it.
fn released(operation: &str) -> serde_json::Value {
    serde_json::json!({
        "state": "released",
        "operation_id": operation,
        "terminal_digest": "4".repeat(64),
    })
}

fn binding_name(operation: &str) -> String {
    format!("{OPS}/operations/{operation}/binding.json")
}

/// Rewrites object `name`'s JSON: new bytes, a new version.
fn edit_json(memory: &Memory, name: &str, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut value: serde_json::Value = serde_json::from_slice(&memory.raw(name).unwrap()).unwrap();
    edit(&mut value);
    memory.set_raw(name, &serde_json::to_vec(&value).unwrap());
}

impl Lab {
    fn target(&self) -> TargetBinding {
        self.world.accepted.intent.intent.target.clone()
    }

    fn control(&self) -> Objects {
        Objects::new(self.world.memory.clone(), CONTROL)
    }

    /// Publishes a control state that knows `TENANT` and has no slot.
    fn publish_control(&self) {
        let (credentials, _) = credentials::tests::issued(&[], 0);
        let tenants = tenants::Store::for_test(vec![tenants::Tenant::for_test(TENANT, None)]);
        self.control()
            .create(
                ControlState::import(&credentials, Some(&tenants)).unwrap(),
                1,
            )
            .unwrap();
    }

    /// Publishes a control state in which `operation` holds `TENANT`'s
    /// slot, uncancelled, at the fixture target's lifecycle generation.
    fn reserve_slot(&self, operation: &str) {
        self.publish_control();
        self.control()
            .update(2, |state| {
                state.reserve(TENANT, operation, OperationKind::Create, &request_digest())
            })
            .unwrap();
        // A tenant's first reservation is generation 1; the fixture's is 7.
        let generation = self.target().lifecycle_generation.0;
        self.edit_control(|state| state["lifecycle"][0]["generation"] = generation.into());
    }

    fn request_cancel(&self) {
        self.control()
            .update(3, |state| state.request_cancel(TENANT, LIFECYCLE, 3))
            .unwrap();
    }

    fn edit_control(&self, edit: impl FnOnce(&mut serde_json::Value)) {
        edit_json(&self.world.memory, CONTROL, edit);
    }

    fn edit_binding(&self, operation: &str, edit: impl FnOnce(&mut serde_json::Value)) {
        edit_json(&self.world.memory, &binding_name(operation), edit);
    }

    /// `operation` binds `target` to its reservation of `TENANT`.
    fn bind(&self, operation: &str, target: &TargetBinding) -> Result<Binding, ApiError> {
        self.operations()
            .bind_target(&self.control(), &self.guards(), TENANT, operation, target)
    }

    /// Step 1 for `attempt` of `LIFECYCLE` on the fixture's target, over
    /// the production slot port.
    fn own_bound(&self, attempt: &str) -> Result<Owned, Error> {
        let owner = Owner {
            tenant: TENANT.into(),
            operation_id: LIFECYCLE.into(),
            attempt: attempt.into(),
            target: self.target(),
        };
        own(
            &self.deployments.slots(),
            &self.operations(),
            self.world.memory.clone(),
            owner,
            None,
        )
    }
}

/// DD-009 CR-S5-L1: the production slot port reports exactly what the
/// published control state holds, with the target its holder bound.
/// Nothing published, no entry for the tenant and a released slot have no
/// holder. A holder that bound no target is reported with none, and a
/// requested cancellation is reported with the bound target kept. The
/// binding record is create-only and stays after its slot is released; the
/// tenant's next holder is reported unbound, not with it, and the former
/// holder's step 1 is refused as foreign.
#[test]
fn dd009_control_slots_report_the_holder_and_the_target_it_bound() {
    let lab = Lab::new();
    let slots = lab.deployments.slots();
    assert_eq!(slots.slot(TENANT), Ok(None), "nothing published");
    lab.reserve_slot(LIFECYCLE);
    assert_eq!(slots.slot(OTHER), Ok(None), "another tenant's slot");
    let unbound = Slot {
        tenant: TENANT.into(),
        operation_id: LIFECYCLE.into(),
        target: None,
        guard_bound: None,
        cancellation_requested: false,
    };
    assert_eq!(slots.slot(TENANT), Ok(Some(unbound.clone())));
    let binding = lab.bind(LIFECYCLE, &lab.target()).unwrap();
    assert_eq!(binding.guard_bound, None, "no guard object yet");
    let bound = Slot {
        target: Some(lab.target()),
        ..unbound.clone()
    };
    assert_eq!(slots.slot(TENANT), Ok(Some(bound.clone())));
    lab.request_cancel();
    assert_eq!(
        slots.slot(TENANT),
        Ok(Some(Slot {
            cancellation_requested: true,
            ..bound
        }))
    );
    lab.edit_control(|state| state["lifecycle"][0]["slot"] = released(LIFECYCLE));
    assert_eq!(slots.slot(TENANT), Ok(None), "a released slot");
    assert_eq!(lab.operations().binding(LIFECYCLE).unwrap(), Some(binding));
    lab.control()
        .update(4, |state| {
            state.reserve(TENANT, OTHER, OperationKind::Create, &request_digest())
        })
        .unwrap();
    assert_eq!(
        slots.slot(TENANT),
        Ok(Some(Slot {
            operation_id: OTHER.into(),
            ..unbound
        }))
    );
    assert_eq!(
        lab.own_bound(OWNER).err(),
        Some(Error::Lifecycle("lifecycle_slot_foreign"))
    );
}

/// DD-009 CR-S5-L1: any doubt about the slot is `SlotUnavailable`, never
/// "no holder": an unreadable or corrupt control state; an unreadable or
/// corrupt binding record, or one with an unknown field, another schema or
/// an empty guard version; and a record that disagrees with its path or
/// its slot (another operation, tenant, request or generation, or a target
/// of another generation). Step 1 refuses each before anything is written.
#[test]
fn dd009_control_slots_refuse_every_doubt_as_unavailable() {
    type Arm = fn(&Lab);
    // A store fault applies to one read, so it is armed again for each.
    let faults: [(&str, Arm); 2] = [
        ("control state unreadable", |lab| {
            lab.world
                .memory
                .fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
        }),
        ("binding unreadable", |lab| {
            lab.world
                .memory
                .fault(Op::Get, "binding.json", Fault::Before, 0, 1);
        }),
    ];
    let edits: [(&str, Arm); 10] = [
        ("control state corrupt", |lab| {
            lab.world.memory.set_raw(CONTROL, b"{}");
        }),
        ("binding corrupt", |lab| {
            lab.world.memory.set_raw(&binding_name(LIFECYCLE), b"{}");
        }),
        ("binding with an unknown field", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| binding["unknown"] = 1.into());
        }),
        ("binding of another schema", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| {
                binding["schema"] = "vlite.lifecycle-target-binding/2".into();
            });
        }),
        ("binding of another operation", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| {
                binding["operation_id"] = OTHER.into();
            });
        }),
        ("binding of another tenant", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| binding["tenant"] = OTHER.into());
        }),
        ("binding of another request", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| {
                binding["request_digest"] = "cd".repeat(32).into();
            });
        }),
        ("binding of another generation", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| {
                binding["lifecycle_generation"] = 8.into();
                binding["target"]["lifecycle_generation"] = "8".into();
            });
        }),
        ("binding of a target of another generation", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| {
                binding["target"]["lifecycle_generation"] = "8".into();
            });
        }),
        ("binding with an empty guard version", |lab| {
            lab.edit_binding(LIFECYCLE, |binding| binding["guard_bound"] = "".into());
        }),
    ];
    let cases = faults
        .into_iter()
        .map(|case| (case, true))
        .chain(edits.into_iter().map(|case| (case, false)));
    let mut wrong = Vec::new();
    for ((case, arm), fault) in cases {
        let lab = Lab::new();
        lab.reserve_slot(LIFECYCLE);
        lab.bind(LIFECYCLE, &lab.target()).unwrap();
        if !fault {
            arm(&lab);
        }
        let before = objects(&lab.world);
        if fault {
            arm(&lab);
        }
        let got = lab.own_bound(OWNER).err();
        if fault {
            arm(&lab);
        }
        let slot = lab.deployments.slots().slot(TENANT);
        if got != Some(Error::Lifecycle("lifecycle_slot_unavailable"))
            || slot != Err(SlotUnavailable)
        {
            // A wrong answer may have left a store fault armed.
            wrong.push(format!(
                "{case}: step 1 got {got:?}, the port read {slot:?}"
            ));
        } else if objects(&lab.world) != before {
            wrong.push(format!("{case}: step 1 wrote"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 CR-S5-L1, end to end over the production slot port. A holder
/// that has bound no target cannot take step 1, and nothing is written.
/// Once bound, step 1 holds the guard; a retry of the binding returns the
/// recorded one, and a binding of another target is refused and writes
/// nothing. Steps 2-6 then run to T, reading the control state at every
/// acting transition. A cancellation requested there after T refuses the
/// suffix and still settles the receipt; T runs once.
#[test]
fn dd009_a_holder_owns_and_transfers_only_the_target_it_bound() {
    struct Never;
    impl Suffix for Never {
        fn after_transfer(&mut self, _: &TransferReceipt) -> Result<SuffixResult, Error> {
            panic!("the suffix ran under a cancellation request");
        }
    }
    let lab = Lab::new();
    lab.reserve_slot(LIFECYCLE);
    let before = objects(&lab.world);
    assert_eq!(
        lab.own_bound(OWNER).err(),
        Some(Error::Lifecycle("lifecycle_target_mismatch"))
    );
    assert_eq!(objects(&lab.world), before, "an unbound holder took step 1");
    let binding = lab.bind(LIFECYCLE, &lab.target()).unwrap();
    let owned = lab.own_bound(OWNER).unwrap();
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
    assert_eq!(lab.bind(LIFECYCLE, &lab.target()).unwrap(), binding);
    let mut other = lab.target();
    other.authority_store_id.push_str("-other");
    let before = objects(&lab.world);
    assert_eq!(
        lab.bind(LIFECYCLE, &other).err().map(|error| error.code),
        Some("lifecycle_target_mismatch")
    );
    assert_eq!(objects(&lab.world), before, "a refused binding wrote");

    let mut driver = lab.driver_over(&owned, lab.deployments.slots(), |_| {});
    driver.reserve(&lab.world.accepted, LIFECYCLE).unwrap();
    let ready = driver.publish_report(lab.id(), LIFECYCLE, 2).unwrap();
    let acknowledged = driver
        .acknowledge(lab.id(), LIFECYCLE, acknowledgement(&ready))
        .unwrap();
    let pending = driver
        .prepare(lab.id(), LIFECYCLE, acknowledged.operation_generation.0)
        .unwrap();
    let done = driver
        .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
        .unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    lab.request_cancel();
    let receipt = driver.transferred(lab.id()).unwrap();
    assert_eq!(receipt.record().epoch, lab.world.initial.epoch + 1);
    assert_eq!(
        driver.after_transfer(lab.id(), &mut Never),
        Err(Error::Lifecycle("lifecycle_cancellation_requested"))
    );
    assert_eq!(lab.world.count(), 1, "T ran again");
}

/// DD-009 CR-S5-L1: only the holder of the tenant's slot binds a target:
/// uncancelled, at the target's lifecycle generation, and only while no
/// operation holds the target's guard (this one included: it binds before
/// step 1). An unreadable control state, binding record or guard refuses
/// too. No refusal writes anything.
#[test]
fn dd009_only_an_uncancelled_holder_binds_a_target_before_any_guard() {
    type Setup = fn(&Lab) -> TargetBinding;
    let refusals: [(&str, Setup, &str); 9] = [
        ("no control state", Lab::target, "control_state_missing"),
        (
            "no slot",
            |lab| {
                lab.publish_control();
                lab.target()
            },
            "lifecycle_not_reserved",
        ),
        (
            "another holder",
            |lab| {
                lab.reserve_slot(OTHER);
                lab.target()
            },
            "lifecycle_not_reserved",
        ),
        (
            "a released slot",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                lab.edit_control(|state| state["lifecycle"][0]["slot"] = released(LIFECYCLE));
                lab.target()
            },
            "lifecycle_not_reserved",
        ),
        (
            "cancellation requested",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                lab.request_cancel();
                lab.target()
            },
            "lifecycle_cancellation_requested",
        ),
        (
            "another lifecycle generation",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                let mut target = lab.target();
                target.lifecycle_generation = 8u64.into();
                target
            },
            "lifecycle_target_mismatch",
        ),
        (
            "a guard another operation holds",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                lab.guards().hold(TENANT, OTHER).unwrap();
                lab.target()
            },
            "lifecycle_guard_held",
        ),
        (
            "a guard another operation write-enabled",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                lab.guards().hold(TENANT, OTHER).unwrap();
                lab.guards().enable_writes(TENANT, OTHER).unwrap();
                lab.target()
            },
            "lifecycle_guard_held",
        ),
        (
            "a guard this operation holds",
            |lab| {
                lab.reserve_slot(LIFECYCLE);
                lab.guards().hold(TENANT, LIFECYCLE).unwrap();
                lab.target()
            },
            "lifecycle_guard_held",
        ),
    ];
    type Arm = fn(&Lab);
    let faults: [(&str, Arm, &str); 3] = [
        (
            "control state unreadable",
            |lab| {
                lab.world
                    .memory
                    .fault(Op::Get, CONTROL, Fault::Refuse, 0, 1);
            },
            "control_state_unavailable",
        ),
        (
            "binding record unreadable",
            |lab| {
                lab.world
                    .memory
                    .fault(Op::Get, "binding.json", Fault::Refuse, 0, 1);
            },
            "operation_store_unavailable",
        ),
        (
            "guard unreadable",
            |lab| {
                lab.world
                    .memory
                    .fault(Op::Get, "lifecycle-guard.json", Fault::Refuse, 0, 1);
            },
            "lifecycle_guard_unavailable",
        ),
    ];
    let mut wrong = Vec::new();
    // A refusal with another code may have left a store fault armed, so
    // only a refusal with the expected code is checked for writes.
    let mut check = |case: &str, lab: &Lab, target, code, before| {
        let got = lab.bind(LIFECYCLE, &target).err().map(|error| error.code);
        if got != Some(code) {
            wrong.push(format!("{case}: got {got:?}, want {code}"));
        } else if objects(&lab.world) != before {
            wrong.push(format!("{case}: a refused binding wrote"));
        }
    };
    for (case, setup, code) in refusals {
        let lab = Lab::new();
        let target = setup(&lab);
        let before = objects(&lab.world);
        check(case, &lab, target, code, before);
    }
    for (case, arm, code) in faults {
        let lab = Lab::new();
        lab.reserve_slot(LIFECYCLE);
        let before = objects(&lab.world);
        arm(&lab);
        check(case, &lab, lab.target(), code, before);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 CR-S5-L1: a binding records the guard version it saw, and the
/// first writer wins. A guard another operation released is bound by
/// version: a retry returns the recorded binding, the slot port reports
/// the version and step 1 holds over exactly it. A racing binder that
/// lands first decides: this call returns the racer's record of the same
/// reservation (its guard version, not this call's) and refuses one of
/// another target, which stays.
#[test]
fn dd009_a_binding_records_its_guard_version_and_the_first_writer_wins() {
    let lab = Lab::new();
    lab.reserve_slot(LIFECYCLE);
    lab.guards().hold(TENANT, OTHER).unwrap();
    lab.guards().release(TENANT, OTHER).unwrap();
    let (_, version) = lab.guards().version().unwrap().unwrap();
    let binding = lab.bind(LIFECYCLE, &lab.target()).unwrap();
    assert_eq!(binding.guard_bound.as_ref(), Some(&version));
    assert_eq!(lab.bind(LIFECYCLE, &lab.target()).unwrap(), binding);
    let slot = lab.deployments.slots().slot(TENANT).unwrap().unwrap();
    assert_eq!(slot.guard_bound, Some(version));
    lab.own_bound(OWNER).unwrap();
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));

    for same in [true, false] {
        let lab = Lab::new();
        lab.reserve_slot(LIFECYCLE);
        let mut racer = lab.target();
        if !same {
            racer.authority_store_id.push_str("-other");
        }
        let memory = lab.world.memory.clone();
        let theirs = racer.clone();
        lab.world.memory.hook(Op::Put, "binding.json", move || {
            let guards = Guards::new(memory.clone(), PREFIX);
            guards.hold(TENANT, OTHER).unwrap();
            guards.release(TENANT, OTHER).unwrap();
            Operations::new(memory.clone(), OPS)
                .bind_target(
                    &Objects::new(memory.clone(), CONTROL),
                    &guards,
                    TENANT,
                    LIFECYCLE,
                    &theirs,
                )
                .unwrap();
        });
        let got = lab.bind(LIFECYCLE, &lab.target());
        let recorded = lab.operations().binding(LIFECYCLE).unwrap().unwrap();
        let (_, version) = lab.guards().version().unwrap().unwrap();
        assert_eq!(recorded.target, racer, "same: {same}");
        assert_eq!(recorded.guard_bound, Some(version), "same: {same}");
        if same {
            assert_eq!(got.unwrap(), recorded, "this call's own guard version");
        } else {
            assert_eq!(
                got.err().map(|error| error.code),
                Some("lifecycle_target_mismatch")
            );
        }
    }
}

/// The fixture's authority record, read through its store.
fn authority(lab: &Lab) -> Observed {
    AuthorityStore::new(lab.world.memory.clone(), PREFIX.into())
        .read()
        .unwrap()
}

impl Lab {
    /// Marks the authority record `disposable-v1` (a managed target).
    fn mark(&self) {
        self.set_profile(Some(WriterProfile::DisposableV1));
    }

    /// Rewrites the authority record with `profile`, raw: no transition
    /// writes or removes a profile.
    fn set_profile(&self, profile: Option<WriterProfile>) {
        let mut record = authority(self).record;
        record.writer_profile = profile;
        self.world.memory.set_raw(
            &format!("{PREFIX}authority.json"),
            &serde_json::to_vec(&record).unwrap(),
        );
    }

    /// The production adapter over the fixture's authority store, bound to
    /// the fixture target's store ID and prefix.
    fn authority_adapter(&self) -> AuthorityAdapter {
        let target = &self.world.accepted.intent.intent.target;
        AuthorityAdapter::new(
            self.world.memory.clone(),
            &target.authority_store_id,
            &target.authority_prefix,
        )
    }

    /// `owned`'s phase-two driver over the lifecycle adapter wrapping the
    /// production adapter.
    fn production(&self, owned: &Owned) -> Driver<'_, Managed<AuthorityAdapter, Slots>> {
        let managed = Managed::new(
            self.authority_adapter(),
            self.slots.clone(),
            self.operations(),
            self.world.memory.clone(),
            owned.clone(),
        );
        Driver::recording(&self.world.journal, managed)
    }
}

/// Drives the operation over `driver` to just before `step` (not reserve).
fn drive<A: OfflineAdapter>(lab: &Lab, driver: &mut Driver<'_, A>, step: Step) -> Status {
    let reserved = driver.reserve(&lab.world.accepted, LIFECYCLE).unwrap();
    if step == Step::Report {
        return reserved;
    }
    let ready = driver
        .publish_report(lab.id(), LIFECYCLE, reserved.operation_generation.0)
        .unwrap();
    if step == Step::Acknowledge {
        return ready;
    }
    let acknowledged = driver
        .acknowledge(lab.id(), LIFECYCLE, acknowledgement(&ready))
        .unwrap();
    if step == Step::Prepare {
        return acknowledged;
    }
    driver
        .prepare(lab.id(), LIFECYCLE, acknowledged.operation_generation.0)
        .unwrap()
}

/// DD-009 decision 23(b): a managed target's step 4 is the disposable-v1
/// marker in the exact authority observation the report describes and the
/// transfer CAS is conditioned on. No stop, exclusion or prior-operation
/// proof exists anywhere here. Over the production adapter, steps 2-6 run
/// to T. The reservation's barrier retires the record's version without
/// changing the record. T writes E+1 with the head as its base, no writer
/// and the marker kept. The receipt reads back, and a retry never runs T
/// again.
#[test]
fn dd009_a_managed_target_transfers_on_its_marker_without_any_arm_proof() {
    let lab = Lab::new();
    lab.mark();
    let owned = lab.own(OWNER, None).unwrap();
    let before = authority(&lab);
    let mut driver = lab.production(&owned);
    let reserved = driver.reserve(&lab.world.accepted, LIFECYCLE).unwrap();
    let barrier = authority(&lab);
    assert_eq!(barrier.record, before.record);
    assert_ne!(barrier.etag, before.etag, "the barrier retired the version");
    let ready = driver
        .publish_report(lab.id(), LIFECYCLE, reserved.operation_generation.0)
        .unwrap();
    assert_eq!(ready.phase, OperationPhase::ReportReady);
    let acknowledged = driver
        .acknowledge(lab.id(), LIFECYCLE, acknowledgement(&ready))
        .unwrap();
    let pending = driver
        .prepare(lab.id(), LIFECYCLE, acknowledged.operation_generation.0)
        .unwrap();
    let done = driver
        .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
        .unwrap();
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    let landed = authority(&lab);
    assert_eq!(landed.record.epoch, before.record.epoch + 1);
    assert_eq!(landed.record.base, before.record.head);
    assert!(landed.record.head.is_none() && landed.record.writer_id.is_none());
    assert_eq!(landed.record.phase, Phase::Recovering);
    assert_eq!(
        landed.record.writer_profile,
        Some(WriterProfile::DisposableV1)
    );
    let receipt = driver.transferred(lab.id()).unwrap();
    assert_eq!(receipt.record(), &landed.record);
    assert_eq!(
        driver.dispatch(lab.id(), LIFECYCLE, done.operation_generation.0),
        Err(Error::Indeterminate)
    );
    assert_eq!(driver.transferred(lab.id()).unwrap(), receipt);
    assert_eq!(authority(&lab), landed, "one T");
}

/// DD-009 decision 23(b): only a managed observation takes the managed step
/// 4. Over the production adapter a legacy record has none of the legacy
/// proofs, so its report is refused and nothing is reported or lands. A
/// marked record rewritten without its marker after the report (a raw
/// write: no transition removes a profile) is no longer the version the
/// transfer CAS is conditioned on, so prepare and dispatch refuse and
/// nothing lands.
#[test]
fn dd009_only_a_managed_observation_takes_the_managed_step_four() {
    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let mut driver = lab.production(&owned);
    let reserved = drive(&lab, &mut driver, Step::Report);
    let before = authority(&lab);
    assert_eq!(
        driver.publish_report(lab.id(), LIFECYCLE, reserved.operation_generation.0),
        Err(Error::MissingProof)
    );
    assert_eq!(lab.world.status(), reserved, "nothing was reported");
    assert_eq!(authority(&lab), before, "nothing landed");
    for step in [Step::Prepare, Step::Dispatch] {
        let lab = Lab::new();
        lab.mark();
        let owned = lab.own(OWNER, None).unwrap();
        let mut driver = lab.production(&owned);
        let status = drive(&lab, &mut driver, step);
        lab.set_profile(None);
        let unmarked = authority(&lab);
        let generation = status.operation_generation.0;
        let result = match step {
            Step::Prepare => driver.prepare(lab.id(), LIFECYCLE, generation),
            _ => driver.dispatch(lab.id(), LIFECYCLE, generation),
        };
        assert_eq!(result, Err(Error::Stale), "{step:?}");
        assert_eq!(lab.world.status(), status, "{step:?}: no step recorded");
        assert_eq!(authority(&lab), unmarked, "{step:?}: nothing landed");
    }
}

/// DD-009 decision 23: the production adapter observes and acts on exactly
/// the authority store and prefix it was built for. A target that binds
/// another store or prefix is refused (`Binding`) before any read or
/// write.
#[test]
fn dd009_the_production_adapter_acts_only_on_its_store_and_prefix() {
    let lab = Lab::new();
    lab.mark();
    let target = lab.world.accepted.intent.intent.target.clone();
    let mut adapter = lab.authority_adapter();
    let snapshot = adapter.authority(&target).unwrap();
    let mut candidate = snapshot.record.clone();
    candidate.epoch += 1;
    candidate.base = candidate.head.take().or(candidate.base);
    candidate.writer_id = None;
    candidate.phase = Phase::Recovering;
    candidate.claimed_unix_ms = None;
    type Rebind = fn(&mut TargetBinding);
    let rows: [(&str, Rebind); 2] = [
        ("another store", |t| t.authority_store_id.push_str("-other")),
        ("another prefix", |t| t.authority_prefix = "other/".into()),
    ];
    for (name, rebind) in rows {
        let mut other = target.clone();
        rebind(&mut other);
        let before = lab.world.memory.names();
        let bytes = lab.world.memory.raw("authority/authority.json");
        lab.world
            .memory
            .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
        assert_eq!(adapter.authority(&other), Err(Error::Binding), "{name}");
        assert_eq!(
            adapter.retire_authority(&other),
            Err(Error::Binding),
            "{name}"
        );
        assert_eq!(
            adapter.compare_exchange(&other, &snapshot, &candidate),
            Err(Error::Binding),
            "{name}"
        );
        assert_eq!(lab.world.memory.names(), before, "{name}");
        assert_eq!(
            lab.world.memory.raw("authority/authority.json"),
            bytes,
            "{name}: nothing written"
        );
        // The armed refusal is still unconsumed: nothing read either.
        assert_eq!(
            adapter.authority(&target),
            Err(Error::Indeterminate),
            "{name}"
        );
    }
}

/// DD-009 decision 23: the production adapter alone grants nothing that
/// needs a lifecycle owner. It never reserves, never owns and never passes
/// the guard check: only the lifecycle adapter (`Managed`) supplies those,
/// from the tenant's slot, the operation's fence and the guard it holds.
#[test]
fn dd009_the_production_adapter_alone_never_reserves_owns_or_guards() {
    let lab = Lab::new();
    lab.mark();
    let target = lab.world.accepted.intent.intent.target.clone();
    let mut adapter = lab.authority_adapter();
    assert_eq!(
        adapter.reservation(&lab.world.accepted.intent, LIFECYCLE),
        Err(Error::Ownership)
    );
    let reservation = Reservation {
        operation_id: lab.id().into(),
        owner: LIFECYCLE.into(),
        tenant: TENANT.into(),
        generation: 8,
        target: target.clone(),
    };
    for settling in [false, true] {
        assert_eq!(
            adapter.check_owner(&reservation, settling),
            Err(Error::Ownership),
            "{settling}"
        );
        assert_eq!(
            adapter.check_guard(&target, settling),
            Err(Error::Ownership),
            "{settling}"
        );
    }
    let before = authority(&lab);
    let mut driver = Driver::recording(&lab.world.journal, adapter);
    assert_eq!(
        driver.reserve(&lab.world.accepted, LIFECYCLE),
        Err(Error::Ownership)
    );
    assert!(lab.unreserved());
    assert_eq!(authority(&lab), before);
}

/// DD-009 decision 23(b): the managed step 4 drops the ARM proofs, never
/// the lifecycle owner. Over the production adapter, every step that takes
/// it (report, prepare and dispatch) re-reads the slot, the actuator fence
/// and the guard. A refusal writes nothing, and nothing lands.
#[test]
fn dd009_the_managed_step_four_rechecks_the_lifecycle_owner() {
    type Tamper = fn(&Lab);
    let tampers: [(&str, Tamper, &str); 4] = [
        (
            "slot released",
            |lab| lab.slots.set(Ok(None)),
            "lifecycle_slot_not_held",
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
    for step in [Step::Report, Step::Prepare, Step::Dispatch] {
        for (case, tamper, code) in tampers {
            let lab = Lab::new();
            lab.mark();
            let owned = lab.own(OWNER, None).unwrap();
            let status = drive(&lab, &mut lab.production(&owned), step);
            tamper(&lab);
            let before = objects(&lab.world);
            let mut driver = lab.production(&owned);
            let generation = status.operation_generation.0;
            let got = match step {
                Step::Report => driver.publish_report(lab.id(), LIFECYCLE, generation),
                Step::Prepare => driver.prepare(lab.id(), LIFECYCLE, generation),
                _ => driver.dispatch(lab.id(), LIFECYCLE, generation),
            }
            .map(|status| status.phase);
            if got != Err(Error::Lifecycle(code)) {
                wrong.push(format!("{step:?}, {case}: got {got:?}"));
            }
            if objects(&lab.world) != before {
                wrong.push(format!("{step:?}, {case}: a refused step wrote"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 decision 23(b), FR-006: the managed step 4 settles a landed T
/// under a requested cancellation, and refuses new work under one. A
/// request that lands between the dispatch's last check and its CAS lets T
/// land, and the holder still seals `TransferPrepared` with its receipt. A
/// request that lands once the dispatch is journaled, before its last
/// check, stops T: nothing lands and the journal stays `Reconciling`.
#[test]
fn dd009_a_managed_transfer_settles_under_a_requested_cancellation() {
    for (needle, lands) in [
        ("authority/authority.json", true),
        ("failover-operations/", false),
    ] {
        let lab = Lab::new();
        lab.mark();
        let owned = lab.own(OWNER, None).unwrap();
        let pending = drive(&lab, &mut lab.production(&owned), Step::Dispatch);
        let before = authority(&lab);
        let slots = lab.slots.clone();
        lab.world.memory.hook(Op::Put, needle, move || {
            slots.edit(|slot| slot.cancellation_requested = true);
        });
        let mut driver = lab.production(&owned);
        let dispatched = driver
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
            .map(|status| status.phase);
        assert!(lab.slots.get().unwrap().unwrap().cancellation_requested);
        if lands {
            assert_eq!(dispatched, Ok(OperationPhase::TransferPrepared));
            let receipt = driver.transferred(lab.id()).unwrap();
            assert_eq!(receipt.record(), &authority(&lab).record);
            assert_eq!(receipt.record().epoch, before.record.epoch + 1);
        } else {
            assert_eq!(
                dispatched,
                Err(Error::Lifecycle("lifecycle_cancellation_requested"))
            );
            assert_eq!(lab.world.status().phase, OperationPhase::Reconciling);
            assert_eq!(authority(&lab), before, "T landed");
        }
    }
}

/// DD-009 decision 23(b): the marker is evidence only in a record of this
/// target's identity, the one its report describes. A marked record of
/// another installation, scope or lineage takes the legacy step 4, so over
/// the production adapter its report refuses `MissingProof` (the legacy
/// proofs it lacks), and nothing is reported or lands.
#[test]
fn dd009_a_marker_of_another_identity_is_no_managed_evidence() {
    type Change = fn(&mut Record);
    let rows: [(&str, Change); 3] = [
        ("another installation", |r| {
            r.installation_id = "other".into()
        }),
        ("another scope", |r| r.scope_id = "other".into()),
        ("another lineage", |r| r.lineage = "fedcba9876543210".into()),
    ];
    for (name, change) in rows {
        let lab = Lab::new();
        let owned = lab.own(OWNER, None).unwrap();
        let mut record = authority(&lab).record;
        record.writer_profile = Some(WriterProfile::DisposableV1);
        change(&mut record);
        lab.world.memory.set_raw(
            &format!("{PREFIX}authority.json"),
            &serde_json::to_vec(&record).unwrap(),
        );
        let mut driver = lab.production(&owned);
        let reserved = drive(&lab, &mut driver, Step::Report);
        let before = authority(&lab);
        assert_eq!(before.record, record, "{name}");
        assert_eq!(
            driver.publish_report(lab.id(), LIFECYCLE, reserved.operation_generation.0),
            Err(Error::MissingProof),
            "{name}"
        );
        assert_eq!(lab.world.status(), reserved, "{name}: reported");
        assert_eq!(authority(&lab), before, "{name}: landed");
    }
}

/// DD-009 decision 23: the production adapter's store outcomes. A read of
/// a missing record is `MissingProof`, of an invalid one `Invalid`, and one
/// it cannot complete `Indeterminate`. The barrier of a missing record is
/// `MissingProof`, and one it cannot complete or prove `Indeterminate`. The
/// CAS on a retired version is `Conflict`, which dispatch settles through
/// reconcile. An unknown outcome that landed counts; one read back as not
/// landed while its version is unchanged is `Indeterminate` (review
/// 69104bc4 F4: it may yet land). A record other than the exact successor
/// is `Invalid`, which dispatch does not treat as a race, before any write.
#[test]
fn dd009_the_production_adapter_maps_each_store_outcome() {
    let lab = Lab::new();
    lab.mark();
    let memory = &lab.world.memory;
    let key = format!("{PREFIX}authority.json");
    let target = lab.world.accepted.intent.intent.target.clone();
    let mut adapter = lab.authority_adapter();
    for fault in [Fault::Refuse, Fault::Before] {
        memory.fault(Op::Get, "authority.json", fault, 0, 1);
        assert_eq!(adapter.authority(&target), Err(Error::Indeterminate));
        memory.fault(Op::Get, "authority.json", fault, 0, 1);
        assert_eq!(adapter.retire_authority(&target), Err(Error::Indeterminate));
    }
    let bytes = memory.raw(&key).unwrap();
    memory.set_raw(&key, b"{}");
    assert_eq!(adapter.authority(&target), Err(Error::Invalid));
    assert_eq!(adapter.retire_authority(&target), Err(Error::Indeterminate));
    memory.remove(&key);
    assert_eq!(adapter.authority(&target), Err(Error::MissingProof));
    assert_eq!(adapter.retire_authority(&target), Err(Error::MissingProof));
    assert_eq!(memory.raw(&key), None, "the barrier created a record");
    memory.set_raw(&key, &bytes);
    let before = adapter.authority(&target).unwrap();
    memory.fault(Op::Put, "authority.json", Fault::Refuse, 0, 1);
    assert_eq!(adapter.retire_authority(&target), Err(Error::Indeterminate));
    assert_eq!(adapter.authority(&target).unwrap(), before);
    assert_eq!(adapter.retire_authority(&target), Ok(()));
    let retired = adapter.authority(&target).unwrap();
    assert_eq!(retired.record, before.record);
    assert_ne!(retired.etag, before.etag);
    let successor = |current: &Snapshot| {
        let mut record = current.record.clone();
        record.epoch += 1;
        record.base = record.head.take().or(record.base);
        record.writer_id = None;
        record.phase = Phase::Recovering;
        record.claimed_unix_ms = None;
        record.revision = "d".repeat(32);
        record
    };
    let good = successor(&retired);
    assert_eq!(
        adapter.compare_exchange(&target, &before, &successor(&before)),
        Err(Error::Conflict),
        "a retired version"
    );
    let mut other = good.clone();
    other.epoch += 1;
    assert_eq!(
        adapter.compare_exchange(&target, &retired, &other),
        Err(Error::Invalid)
    );
    memory.fault(Op::Put, "authority.json", Fault::Refuse, 0, 1);
    assert_eq!(
        adapter.compare_exchange(&target, &retired, &good),
        Err(Error::Indeterminate)
    );
    memory.fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_eq!(
        adapter.compare_exchange(&target, &retired, &good),
        Err(Error::Indeterminate),
        "not landed, its version unchanged: it may yet land"
    );
    assert_eq!(adapter.authority(&target).unwrap(), retired, "written");
    memory.fault(Op::Put, "authority.json", Fault::After, 0, 1);
    assert_eq!(adapter.compare_exchange(&target, &retired, &good), Ok(()));
    assert_eq!(adapter.authority(&target).unwrap().record, good);
}

/// A managed target's operation driven over the production adapter to a
/// sealed T: the lab, the operation's step-1 ownership, its driver, and
/// the sealed status.
fn transferred_lab() -> (Lab, Owned, Status) {
    let lab = Lab::new();
    lab.mark();
    let owned = lab.own(OWNER, None).unwrap();
    let done = {
        let mut driver = lab.production(&owned);
        let pending = drive(&lab, &mut driver, Step::Dispatch);
        driver
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
            .unwrap()
    };
    assert_eq!(done.phase, OperationPhase::TransferPrepared);
    (lab, owned, done)
}

/// DD-009 decision 23(a): the guard handoff ends the entry point. Before
/// it, no writer may claim (the guard is `Held`). It moves the guard to
/// `WriteEnabled` by this operation, so the successor's claim at E+1
/// passes, while every other transfer still refuses and so does this
/// operation's own transfer grant: T never runs again. The slot, the
/// reservation and custody of the guard stay held. Through the custody
/// grant the receipt still reads back, a retried handoff writes nothing,
/// and the suffix is reached.
#[test]
fn dd009_the_handoff_admits_only_the_successors_claim_and_keeps_custody() {
    struct Counted(usize);
    impl Suffix for Counted {
        fn after_transfer(&mut self, _: &TransferReceipt) -> Result<SuffixResult, Error> {
            self.0 += 1;
            Ok(suffix_pending())
        }
    }
    let (lab, owned, done) = transferred_lab();
    let landed = authority(&lab);
    assert_eq!(
        lab.guards().check_write_enable(),
        Err(Refusal::WriteDisabled),
        "a claim before the handoff"
    );
    let mut driver = lab.production(&owned);
    let receipt = driver.hand_over(lab.id()).unwrap();
    assert_eq!(receipt.record(), &landed.record);
    assert_eq!(lab.guard(), Some((State::WriteEnabled, LIFECYCLE.into())));
    assert_eq!(lab.guards().check_write_enable(), Ok(()), "the successor");
    assert_eq!(lab.guards().check_transfer(), Err(Refusal::Reserved));
    assert_eq!(
        lab.guards()
            .check_owner_transfer(
                &lab.operations(),
                &OwnerTransfer {
                    target: PREFIX,
                    tenant: TENANT,
                    operation_id: LIFECYCLE,
                    fence: owned.fence(),
                },
            )
            .map_err(|error| error.code),
        Err("lifecycle_transfer_write_enabled"),
        "this operation's own transfer"
    );
    assert_eq!(lab.slots.get().unwrap().unwrap().operation_id, LIFECYCLE);
    assert!(!lab.unreserved());
    let version = lab.guards().version().unwrap();
    assert_eq!(driver.transferred(lab.id()).unwrap(), receipt);
    assert_eq!(driver.hand_over(lab.id()).unwrap(), receipt);
    assert_eq!(lab.guards().version().unwrap(), version, "a retry wrote");
    let mut suffix = Counted(0);
    driver.after_transfer(lab.id(), &mut suffix).unwrap();
    assert_eq!(suffix.0, 1);
    assert_eq!(
        driver.dispatch(lab.id(), LIFECYCLE, done.operation_generation.0),
        Err(Error::Indeterminate)
    );
    assert_eq!(authority(&lab), landed, "one T");
}

/// DD-009 decision 23(a): a handoff that fails leaves the guard `Held`, so
/// no writer claims (fail closed), and a retry hands over. A write whose
/// outcome is unknown but landed is reported, and the retry finds it.
#[test]
fn dd009_a_failed_handoff_leaves_the_guard_held_and_no_writer_claims() {
    for (fault, code, landed) in [
        (Fault::Refuse, "lifecycle_guard_unavailable", false),
        (Fault::Before, "lifecycle_guard_indeterminate", false),
        (Fault::After, "lifecycle_guard_indeterminate", true),
    ] {
        let (lab, owned, _) = transferred_lab();
        let mut driver = lab.production(&owned);
        lab.world
            .memory
            .fault(Op::Put, "lifecycle-guard.json", fault, 0, 1);
        assert_eq!(
            driver.hand_over(lab.id()).map(drop),
            Err(Error::Lifecycle(code)),
            "{fault:?}"
        );
        let state = if landed {
            State::WriteEnabled
        } else {
            State::Held
        };
        assert_eq!(lab.guard(), Some((state, LIFECYCLE.into())), "{fault:?}");
        assert_eq!(
            lab.guards().check_write_enable().is_ok(),
            landed,
            "{fault:?}"
        );
        driver.hand_over(lab.id()).unwrap();
        assert_eq!(
            lab.guard(),
            Some((State::WriteEnabled, LIFECYCLE.into())),
            "{fault:?}"
        );
    }
}

/// DD-009 decision 23(a): the handoff is new work. It needs the lifecycle
/// owner (the slot, the fence and the guard) and no requested
/// cancellation. A refusal writes nothing, so the guard stays as it was.
#[test]
fn dd009_the_handoff_needs_its_owner_and_no_cancellation_request() {
    type Tamper = fn(&Lab);
    let tampers: [(&str, Tamper, &str); 4] = [
        (
            "slot released",
            |lab| lab.slots.set(Ok(None)),
            "lifecycle_slot_not_held",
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
    for (case, tamper, code) in tampers {
        let (lab, owned, _) = transferred_lab();
        tamper(&lab);
        let before = objects(&lab.world);
        let got = lab.production(&owned).hand_over(lab.id()).map(drop);
        if got != Err(Error::Lifecycle(code)) {
            wrong.push(format!("{case}: got {got:?}"));
        }
        if objects(&lab.world) != before {
            wrong.push(format!("{case}: a refused handoff wrote"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// DD-009 decision 23(a): writes are never enabled before T, and T never
/// runs once they are. A handoff before T finds no sealed receipt and
/// writes nothing. A guard write-enabled before T (by its holder, out of
/// order) makes the dispatch refuse before anything is journaled, and
/// nothing lands.
#[test]
fn dd009_writes_are_never_enabled_before_t_and_t_refuses_once_they_are() {
    let lab = Lab::new();
    lab.mark();
    let owned = lab.own(OWNER, None).unwrap();
    let mut driver = lab.production(&owned);
    let pending = drive(&lab, &mut driver, Step::Dispatch);
    let before = objects(&lab.world);
    assert_eq!(
        driver.hand_over(lab.id()).map(drop),
        Err(Error::Indeterminate)
    );
    assert_eq!(objects(&lab.world), before, "a handoff before T wrote");
    assert_eq!(lab.guard(), Some((State::Held, LIFECYCLE.into())));
    lab.guards().enable_writes(TENANT, LIFECYCLE).unwrap();
    let unchanged = authority(&lab);
    assert_eq!(
        driver
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
            .map(|status| status.phase),
        Err(Error::Lifecycle("lifecycle_transfer_write_enabled"))
    );
    assert_eq!(authority(&lab), unchanged, "T landed");
    assert_eq!(lab.world.status(), pending, "the dispatch was journaled");
}

impl Lab {
    /// A resumer's settlement adapter over the production adapter, the
    /// slot port and the target's guard, for `LIFECYCLE` on the fixture
    /// target.
    fn settler(&self) -> Settler<Slots> {
        Settler::new(
            self.authority_adapter(),
            self.slots.clone(),
            self.guards(),
            TENANT,
            LIFECYCLE,
            self.target(),
        )
    }

    /// A resumer's settlement of the operation's dispatched T.
    fn settle(&self) -> Result<TransferHistory, Error> {
        Driver::recording(&self.world.journal, self.settler()).settle(self.id(), LIFECYCLE)
    }
}

/// A managed target's T landed but the write sealing it was refused, so its
/// phase two stays `Reconciling` and only `OWNER`, the attempt that sent T,
/// holds the operation's fence. Returns the lab, that attempt's ownership
/// and the authority as T left it (E+1).
fn landed_unsealed() -> (Lab, Owned, Observed) {
    let lab = Lab::new();
    lab.mark();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = drive(&lab, &mut lab.production(&owned), Step::Dispatch);
    lab.world
        .memory
        .fault(Op::Put, "failover-operations/", Fault::Refuse, 1, 1);
    assert_eq!(
        lab.production(&owned)
            .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
            .map(drop),
        Err(Error::Journal(OperationError::Unavailable))
    );
    let landed = authority(&lab);
    assert_eq!(landed.record.epoch, lab.world.initial.epoch + 1, "T landed");
    assert_eq!(lab.world.status().phase, OperationPhase::Reconciling);
    (lab, owned, landed)
}

/// DD-009 decision 23(e), slice E (E2): a resumer, an attempt that never
/// owned the operation, seals a T that landed (`settle` over the
/// settlement adapter) only with custody: the tenant's slot held by
/// exactly this operation on exactly this target, and the guard `Held` by
/// it. Each row breaks one of them, and the settlement refuses with
/// nothing written: the phase two stays `Reconciling`. A requested
/// cancellation does not stop it (FR-006). The settlement claims nothing
/// (the operation journal is unchanged), writes no authority and hands
/// nothing over; the owner then reads the receipt it sealed, and a second
/// settlement writes nothing.
#[test]
fn dd009_e2_a_resumer_seals_a_landed_t_only_with_custody() {
    type Edit = fn(&Lab);
    let guard = format!("{PREFIX}lifecycle-guard.json");
    let rows: [(&str, Edit, &str); 8] = [
        (
            "slot unreadable",
            |lab| lab.slots.set(Err(SlotUnavailable)),
            "lifecycle_slot_unavailable",
        ),
        (
            "slot not held",
            |lab| lab.slots.set(Ok(None)),
            "lifecycle_slot_not_held",
        ),
        (
            "slot held by another operation",
            |lab| lab.slots.edit(|slot| slot.operation_id = OTHER.into()),
            "lifecycle_slot_foreign",
        ),
        (
            "slot bound to another generation",
            |lab| {
                lab.slots
                    .edit_target(|target| target.lifecycle_generation = 8u64.into())
            },
            "lifecycle_target_mismatch",
        ),
        (
            "guard absent",
            |lab| {
                lab.world
                    .memory
                    .remove(&format!("{PREFIX}lifecycle-guard.json"))
            },
            "lifecycle_guard_not_held",
        ),
        (
            "guard released",
            |lab| {
                lab.guards().release(TENANT, LIFECYCLE).unwrap();
            },
            "operation_terminal",
        ),
        (
            "guard held by another operation",
            |lab| {
                edit_json(
                    &lab.world.memory,
                    &format!("{PREFIX}lifecycle-guard.json"),
                    |guard| guard["operation_id"] = OTHER.into(),
                )
            },
            "lifecycle_guard_held",
        ),
        (
            "guard write-enabled",
            |lab| {
                lab.guards().enable_writes(TENANT, LIFECYCLE).unwrap();
            },
            "lifecycle_transfer_write_enabled",
        ),
    ];
    for (name, edit, code) in rows {
        let (lab, _, landed) = landed_unsealed();
        edit(&lab);
        let before = objects(&lab.world);
        assert_eq!(lab.settle(), Err(Error::Lifecycle(code)), "{name}");
        assert_eq!(
            objects(&lab.world),
            before,
            "{name}: a refused settlement wrote"
        );
        assert_eq!(
            lab.world.status().phase,
            OperationPhase::Reconciling,
            "{name}"
        );
        assert_eq!(authority(&lab), landed, "{name}");
    }

    let (lab, owned, landed) = landed_unsealed();
    lab.slots.edit(|slot| slot.cancellation_requested = true);
    let journal = lab.operations().journal(LIFECYCLE).unwrap();
    let held = lab.world.memory.raw(&guard);
    assert_eq!(lab.settle(), Ok(TransferHistory::Landed));
    let status = lab.world.status();
    assert_eq!(status.phase, OperationPhase::TransferPrepared);
    assert_eq!(
        status.terminal,
        Some(TerminalOutcome::TransferPrepared {
            record: Box::new((&landed.record).into()),
            etag: landed.etag.clone(),
        })
    );
    assert_eq!(
        authority(&lab),
        landed,
        "the settlement wrote the authority"
    );
    assert_eq!(
        lab.operations().journal(LIFECYCLE).unwrap(),
        journal,
        "the settlement claimed the operation"
    );
    assert_eq!(lab.world.memory.raw(&guard), held, "the guard moved");
    let receipt = lab.production(&owned).transferred(lab.id()).unwrap();
    assert_eq!(receipt.record(), &landed.record);
    assert_eq!(receipt.etag(), landed.etag);
    let before = objects(&lab.world);
    assert_eq!(lab.settle(), Ok(TransferHistory::Landed));
    assert_eq!(objects(&lab.world), before, "a second settlement wrote");
}

/// DD-009 decision 23(e), slice E (E2): the settlement adapter reads the
/// target's authority and checks custody for a seal, and nothing else. It
/// reserves nothing, has no legacy step-4 proof, refuses custody for new
/// work (`settling` false), checks no owner, and never retires a version
/// or transfers: none of these calls writes the authority. A target other
/// than its own is refused before any read. A legacy T (here reached over
/// the recording fixture's legacy proofs) is therefore never sealed: the
/// settlement refuses `MissingProof` and writes nothing.
#[test]
fn dd009_e2_the_settlement_adapter_never_acts_and_never_seals_a_legacy_t() {
    let (lab, _, landed) = landed_unsealed();
    let target = lab.target();
    let execution = retained_execution(&lab.world);
    let reservation = execution.reservation.clone();
    let expected = execution.expected.clone().unwrap();
    let candidate = execution.candidate.clone().unwrap();
    let mut settler = lab.settler();
    assert_eq!(
        settler.reservation(&lab.world.accepted.intent, LIFECYCLE),
        Err(Error::Ownership)
    );
    assert!(matches!(
        settler.safety(&reservation),
        Err(Error::MissingProof)
    ));
    assert_eq!(settler.check_guard(&target, false), Err(Error::Ownership));
    assert_eq!(
        settler.check_owner(&reservation, true),
        Err(Error::Ownership)
    );
    assert_eq!(settler.retire_authority(&target), Err(Error::Ownership));
    assert_eq!(
        settler.compare_exchange(&target, &expected, &candidate),
        Err(Error::Ownership)
    );
    let mut other = target.clone();
    other.authority_prefix = "other/".into();
    assert_eq!(settler.check_guard(&other, true), Err(Error::Binding));
    assert_eq!(settler.authority(&other), Err(Error::Binding));
    assert_eq!(settler.check_guard(&target, true), Ok(()));
    assert_eq!(settler.authority(&target), Ok(landed.clone().into()));
    assert_eq!(authority(&lab), landed, "the adapter wrote the authority");

    let lab = Lab::new();
    let owned = lab.own(OWNER, None).unwrap();
    let pending = lab.before(&owned, Step::Dispatch);
    lab.world
        .memory
        .fault(Op::Put, "failover-operations/", Fault::Refuse, 1, 1);
    lab.driver(&owned)
        .dispatch(lab.id(), LIFECYCLE, pending.operation_generation.0)
        .unwrap_err();
    assert_eq!(lab.world.status().phase, OperationPhase::Reconciling);
    assert_eq!(authority(&lab).record, candidate_of(&lab), "T landed");
    let before = objects(&lab.world);
    assert_eq!(lab.settle(), Err(Error::MissingProof));
    assert_eq!(objects(&lab.world), before, "a legacy T was sealed");
}

/// The lab operation's T candidate, as its phase two retains it.
fn candidate_of(lab: &Lab) -> Record {
    retained_execution(&lab.world).candidate.unwrap()
}
