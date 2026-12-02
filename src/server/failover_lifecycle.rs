//! DD-009 S5 prefix: the lifecycle coordinator of a managed DD-009 target,
//! frozen steps 1-6 (offline, like phase two).
//!
//! - Step 1, [`own`]: the tenant's global lifecycle slot (the integrator's
//!   [`LifecycleSlots`] port) must be held by exactly this lifecycle
//!   operation on exactly this target, with no cancellation requested.
//!   Only then is the operation journal claimed for the actuator attempt
//!   (its fence) and the target guard held, bound to the guard version the
//!   slot recorded.
//! - Steps 2-6 are the phase-two driver over [`Managed`]. The phase-two
//!   owner is the lifecycle operation, not the actuator attempt: the fence
//!   tells attempts apart, so an attempt that takes the operation over
//!   (with proof that the former one stopped) continues the same journal,
//!   and a retained fence is refused. Every acting transition re-checks
//!   the slot and the owner-scoped transfer grant
//!   (`Guards::check_owner_transfer`: the guard held by this operation,
//!   under this target, at the fence its journal holds now), so the holder
//!   transfers without releasing its guard and nobody else can.
//!   Observations, safety proofs, the barrier and the one CAS come from the
//!   inner adapter unchanged: lifecycle ownership is never a safety proof.
//!   A managed observation's step 4 is phase two's `ManagedEvidence`
//!   (decision 23(b)), with this ownership re-checked at every step.
//! - Step 6 ends in a [`TransferReceipt`], a T receipt only (G6): nothing
//!   here turns it into lifecycle success or releases the slot or the
//!   guard. Steps 7-10 are the [`Suffix`] port (S2, S3, S4, S6); a suffix
//!   failure is retried from the same receipt and never re-runs T.
//! - Decision 23(a): the entry point ends with the guard handoff
//!   ([`Driver::hand_over`]): `Held` to `WriteEnabled` by this operation,
//!   so the successor can claim at E+1 while no transfer is admitted. The
//!   steps after T use the custody grant
//!   (`Guards::check_owner_after_transfer`), which admits that guard; every
//!   step up to and including T keeps the transfer grant, which refuses it.
//! - A requested cancellation refuses every new effect: reserve, report,
//!   acknowledge, prepare, dispatch and the suffix. It never refuses
//!   settling: the cancel itself, or sealing a T that landed and reading
//!   its receipt (FR-006: exact outcomes are reconciled). The slot holder,
//!   the fence and the guard are required either way.
//!
//! Like the phase-two driver, [`Managed`] has no production constructor.
//! [`ControlSlots`] is the production slot port (CR-S5-L1) and
//! [`AuthorityAdapter`] the production inner adapter (decision 23).

use std::sync::Arc;

use super::{Driver, Error, OfflineAdapter, Reservation, Safety, Snapshot};
use crate::server::{
    ApiError,
    authority::{AuthorityError, AuthorityStore, Record},
    cloud_backup::ObjectStore,
    control_state::{self, Objects},
    failover::api::{OperationIntent, TargetBinding, TerminalOutcome},
    tenant_provisioning::{
        ActuatorStopped, Fence, Operations,
        guard::{Guards, OwnerTransfer},
    },
};

/// The tenant's global lifecycle slot as the integrator's control state
/// holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Slot {
    pub(super) tenant: String,
    /// The lifecycle operation holding the slot.
    pub(super) operation_id: String,
    /// The exact target the holder's reservation bound
    /// (`Operations::bind_target`), lifecycle generation included; `None`
    /// when it bound none. Every check needs exactly the owner's target.
    pub(super) target: Option<TargetBinding>,
    /// The target guard version the slot was acquired over (`None`: no
    /// guard object yet). Step 1's hold is bound to it.
    pub(super) guard_bound: Option<String>,
    pub(super) cancellation_requested: bool,
}

/// The slot could not be read now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SlotUnavailable;

/// DD-009 S5, integrator port (CR-S5-L1): the current holder of a tenant's
/// global lifecycle slot, read fresh at every check. `Ok(None)`: no
/// operation holds it.
pub(super) trait LifecycleSlots {
    fn slot(&self, tenant: &str) -> Result<Option<Slot>, SlotUnavailable>;
}

/// DD-009 CR-S5-L1: the production [`LifecycleSlots`]. It reads a tenant's
/// slot in the published control state and the target and guard version
/// its holder bound (`Operations::bind_target`), and writes nothing. A
/// holder that bound no target is reported with none, so step 1 refuses it.
/// A record that disagrees with its slot (tenant, request digest or
/// generation), and any read or parse failure, is `SlotUnavailable`, never
/// `Ok(None)`. `Deployments::slots` builds it over the tenant-deployment
/// surface's own objects.
pub(in crate::server) struct ControlSlots<'a> {
    objects: &'a Objects,
    operations: &'a Operations,
}

impl<'a> ControlSlots<'a> {
    pub(in crate::server) fn new(objects: &'a Objects, operations: &'a Operations) -> Self {
        Self {
            objects,
            operations,
        }
    }
}

impl LifecycleSlots for ControlSlots<'_> {
    fn slot(&self, tenant: &str) -> Result<Option<Slot>, SlotUnavailable> {
        let Some((snapshot, _)) = self.objects.read_published().map_err(|_| SlotUnavailable)?
        else {
            return Ok(None);
        };
        let Some(control_state::Lifecycle {
            generation,
            slot:
                control_state::Slot::Reserved {
                    operation_id,
                    request_digest,
                    cancellation_requested,
                    ..
                },
            ..
        }) = snapshot.lifecycle(tenant)
        else {
            return Ok(None);
        };
        let binding = self
            .operations
            .binding(operation_id)
            .map_err(|_| SlotUnavailable)?;
        let (target, guard_bound) = match binding {
            None => (None, None),
            Some(binding)
                if binding.tenant == tenant
                    && binding.request_digest == *request_digest
                    && binding.lifecycle_generation == *generation =>
            {
                (Some(binding.target), binding.guard_bound)
            }
            Some(_) => return Err(SlotUnavailable),
        };
        Ok(Some(Slot {
            tenant: tenant.to_owned(),
            operation_id: operation_id.clone(),
            target,
            guard_bound,
            cancellation_requested: *cancellation_requested,
        }))
    }
}

/// One lifecycle operation of one tenant on one exact target, acting as
/// one actuator attempt. The operation, not the attempt, is the phase-two
/// owner (and the status `attempt_id`); the attempt holds the fence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Owner {
    pub(super) tenant: String,
    pub(super) operation_id: String,
    pub(super) attempt: String,
    pub(super) target: TargetBinding,
}

/// Step 1 held: the owner and the actuator fence its operation journal
/// granted. Only [`own`] makes one. A retained copy is refused once
/// another attempt takes the operation over, even if this attempt later
/// takes it back under a new fence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Owned {
    owner: Owner,
    fence: Fence,
}

impl Owned {
    pub(super) fn owner(&self) -> &Owner {
        &self.owner
    }

    pub(super) fn fence(&self) -> &Fence {
        &self.fence
    }
}

fn lifecycle(error: ApiError) -> Error {
    Error::Lifecycle(error.code)
}

/// The slot is held by exactly `owner`'s operation on exactly its target,
/// and, unless the step only settles (`settling`), no cancellation is
/// requested.
fn check_slot(slots: &impl LifecycleSlots, owner: &Owner, settling: bool) -> Result<Slot, Error> {
    let slot = slots
        .slot(&owner.tenant)
        .map_err(|SlotUnavailable| Error::Lifecycle("lifecycle_slot_unavailable"))?
        .ok_or(Error::Lifecycle("lifecycle_slot_not_held"))?;
    if slot.tenant != owner.tenant || slot.operation_id != owner.operation_id {
        return Err(Error::Lifecycle("lifecycle_slot_foreign"));
    }
    if slot.target.as_ref() != Some(&owner.target) {
        return Err(Error::Lifecycle("lifecycle_target_mismatch"));
    }
    if slot.cancellation_requested && !settling {
        return Err(Error::Lifecycle("lifecycle_cancellation_requested"));
    }
    Ok(slot)
}

/// Step 1: claim lifecycle and operation ownership of the exact target.
/// The slot is checked before anything is written. Then the operation
/// journal is claimed for `owner.attempt` (taking it over needs `prior`,
/// proof that the former attempt stopped) and the guard of the target's
/// coordination store `objects` is held, bound to the slot's recorded
/// version. A retry by the same attempt is idempotent.
pub(super) fn own(
    slots: &impl LifecycleSlots,
    operations: &Operations,
    objects: Arc<dyn ObjectStore>,
    owner: Owner,
    prior: Option<&ActuatorStopped>,
) -> Result<Owned, Error> {
    let slot = check_slot(slots, &owner, false)?;
    let fence = operations
        .claim(&owner.operation_id, &owner.attempt, prior)
        .map_err(lifecycle)?;
    Guards::new(objects, &owner.target.authority_prefix)
        .hold_bound(
            &owner.tenant,
            &owner.operation_id,
            slot.guard_bound.as_deref(),
        )
        .map_err(lifecycle)?;
    Ok(Owned { owner, fence })
}

/// The phase-two adapter of a managed DD-009 target (steps 2-6).
pub(super) struct Managed<A, S> {
    inner: A,
    slots: S,
    operations: Operations,
    guards: Guards,
    owned: Owned,
}

#[cfg(test)]
impl<A, S> Managed<A, S> {
    pub(super) fn new(
        inner: A,
        slots: S,
        operations: Operations,
        objects: Arc<dyn ObjectStore>,
        owned: Owned,
    ) -> Self {
        let guards = Guards::new(objects, &owned.owner.target.authority_prefix);
        Self {
            inner,
            slots,
            operations,
            guards,
            owned,
        }
    }
}

impl<A, S: LifecycleSlots> Managed<A, S> {
    /// The live slot, then the owner-scoped grant (G2): the guard held by
    /// this operation, under exactly its target, at the fence its journal
    /// holds now. It only reads, so the guard is never released to act.
    fn check(&self, settling: bool) -> Result<(), Error> {
        self.check_grant(settling, false)
    }

    /// After T (decision 23(a)): the live slot, then the custody grant,
    /// which also admits this operation's own write-enabled guard (the
    /// handoff). Only for the steps that follow a sealed T; it grants no
    /// transfer.
    fn check_after_transfer(&self, settling: bool) -> Result<(), Error> {
        self.check_grant(settling, true)
    }

    fn check_grant(&self, settling: bool, after_transfer: bool) -> Result<(), Error> {
        let owner = &self.owned.owner;
        check_slot(&self.slots, owner, settling)?;
        let grant = OwnerTransfer {
            target: &owner.target.authority_prefix,
            tenant: &owner.tenant,
            operation_id: &owner.operation_id,
            fence: &self.owned.fence,
        };
        if after_transfer {
            self.guards
                .check_owner_after_transfer(&self.operations, &grant)
        } else {
            self.guards.check_owner_transfer(&self.operations, &grant)
        }
        .map_err(lifecycle)
    }
}

impl<A: OfflineAdapter, S: LifecycleSlots> OfflineAdapter for Managed<A, S> {
    fn reservation(
        &mut self,
        operation: &OperationIntent,
        owner: &str,
    ) -> Result<Reservation, Error> {
        self.check(false)?;
        let lifecycle = &self.owned.owner;
        if owner != lifecycle.operation_id {
            return Err(Error::Ownership);
        }
        if operation.intent.target != lifecycle.target {
            return Err(Error::Binding);
        }
        Ok(Reservation {
            operation_id: operation.operation_id.clone(),
            owner: lifecycle.operation_id.clone(),
            tenant: lifecycle.tenant.clone(),
            generation: lifecycle
                .target
                .lifecycle_generation
                .0
                .checked_add(1)
                .ok_or(Error::Invalid)?,
            target: lifecycle.target.clone(),
        })
    }

    /// Proofs come only from the inner adapter: holding the slot, the
    /// fence or the guard proves nothing about the old writer.
    fn safety(&mut self, reservation: &Reservation) -> Result<Safety, Error> {
        self.inner.safety(reservation)
    }

    fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error> {
        self.inner.authority(target)
    }

    /// Replaces the legacy check, which refuses the holder too.
    fn check_guard(&mut self, target: &TargetBinding, settling: bool) -> Result<(), Error> {
        if *target != self.owned.owner.target {
            return Err(Error::Binding);
        }
        self.check(settling)
    }

    fn check_owner(&mut self, reservation: &Reservation, settling: bool) -> Result<(), Error> {
        let owner = &self.owned.owner;
        if reservation.owner != owner.operation_id
            || reservation.tenant != owner.tenant
            || reservation.target != owner.target
        {
            return Err(Error::Ownership);
        }
        self.check(settling)
    }

    fn retire_authority(&mut self, target: &TargetBinding) -> Result<(), Error> {
        self.inner.retire_authority(target)
    }

    fn compare_exchange(
        &mut self,
        target: &TargetBinding,
        expected: &Snapshot,
        candidate: &Record,
    ) -> Result<(), Error> {
        self.inner.compare_exchange(target, expected, candidate)
    }
}

/// DD-009 decision 23: the production phase-two adapter of a managed
/// target. It reads, retires (the barrier) and transfers (the one exact
/// CAS, [`AuthorityStore::transfer_exact`]) the authority record of exactly
/// the store and prefix it was built for, refusing any other target
/// (`Binding`) before any I/O. It has no safety proof source: a managed
/// observation needs none (decision 23(b), phase two's managed step 4) and
/// a legacy one stays refused (`MissingProof`). Alone it never reserves,
/// owns or passes the guard check (`Ownership`): only [`Managed`] wrapping
/// it grants those, from the tenant's lifecycle slot, the operation's fence
/// and the guard it holds.
pub(in crate::server) struct AuthorityAdapter {
    store: AuthorityStore,
    store_id: String,
}

impl AuthorityAdapter {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn new(
        objects: Arc<dyn ObjectStore>,
        store_id: &str,
        prefix: &str,
    ) -> Self {
        Self {
            store: AuthorityStore::new(objects, prefix.to_owned()),
            store_id: store_id.to_owned(),
        }
    }

    fn check_target(&self, target: &TargetBinding) -> Result<(), Error> {
        if target.authority_store_id == self.store_id
            && target.authority_prefix == self.store.prefix()
        {
            Ok(())
        } else {
            Err(Error::Binding)
        }
    }
}

impl OfflineAdapter for AuthorityAdapter {
    fn reservation(&mut self, _: &OperationIntent, _: &str) -> Result<Reservation, Error> {
        Err(Error::Ownership)
    }

    fn safety(&mut self, _: &Reservation) -> Result<Safety, Error> {
        Err(Error::MissingProof)
    }

    fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error> {
        self.check_target(target)?;
        self.store
            .read()
            .map(Into::into)
            .map_err(|error| match error {
                AuthorityError::Missing => Error::MissingProof,
                AuthorityError::Invalid => Error::Invalid,
                _ => Error::Indeterminate,
            })
    }

    fn check_guard(&mut self, _: &TargetBinding, _: bool) -> Result<(), Error> {
        Err(Error::Ownership)
    }

    fn check_owner(&mut self, _: &Reservation, _: bool) -> Result<(), Error> {
        Err(Error::Ownership)
    }

    fn retire_authority(&mut self, target: &TargetBinding) -> Result<(), Error> {
        self.check_target(target)?;
        match self.store.barrier() {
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
        self.store
            .transfer_exact(&expected.observed(), candidate)
            .map(drop)
            .map_err(|error| match error {
                AuthorityError::Lost => Error::Conflict,
                AuthorityError::Invalid => Error::Invalid,
                _ => Error::Indeterminate,
            })
    }
}

/// DD-009 S5 G6: step 6's receipt, the T of this lifecycle operation
/// sealed `TransferPrepared` in its phase-two journal. It is a transfer
/// receipt only. It is not lifecycle success, admits no data and releases
/// neither the slot nor the guard, and nothing here turns it into a
/// completion: steps 7-10 and the release follow from their own receipts
/// (S2-S6). Only [`Driver::transferred`] makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TransferReceipt {
    operation_id: String,
    record: Record,
    etag: String,
}

impl TransferReceipt {
    pub(super) fn operation_id(&self) -> &str {
        &self.operation_id
    }

    /// The authority record T wrote: E+1, base frozen, no writer.
    pub(super) fn record(&self) -> &Record {
        &self.record
    }

    /// The record's version when T was sealed. A later authority barrier
    /// may retire this version without changing the record, so step 7 binds
    /// its startup attempt to the record (epoch, revision and base; S2
    /// interface section 9), never to this version.
    pub(super) fn etag(&self) -> &str {
        &self.etag
    }
}

/// Steps 7-10, after T (S2: a fresh private attempt claims against the
/// receipt; S3: baseline, head, data admission and route; S4 and S6:
/// readers and abandoned attempts). Not implemented in this slice. Never
/// called while a cancellation is requested; an implementation re-checks
/// its own preconditions before each of its effects.
pub(super) trait Suffix {
    fn after_transfer(&mut self, receipt: &TransferReceipt) -> Result<(), Error>;
}

impl<A: OfflineAdapter, S: LifecycleSlots> Driver<'_, Managed<A, S>> {
    /// Step 6 settled, for the current lifecycle owner only. It reconciles
    /// read-only (never dispatches) and returns the receipt once the
    /// phase-two journal is sealed `TransferPrepared`. Reading it settles,
    /// so a requested cancellation does not refuse it, and it uses the
    /// custody grant, so it still answers after the handoff. A superseded
    /// operation is `Stale` (F2); `history` settles its T instead.
    pub(super) fn transferred(&mut self, id: &str) -> Result<TransferReceipt, Error> {
        let owner = self.adapter.owned.owner.operation_id.clone();
        self.reconcile(id, &owner)?;
        self.adapter.check_after_transfer(true)?;
        let current = self.load(id)?;
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        let record = execution.candidate.clone().ok_or(Error::Invalid)?;
        let Some(TerminalOutcome::TransferPrepared { etag, .. }) = &current.record.status.terminal
        else {
            return Err(Error::Invalid);
        };
        Ok(TransferReceipt {
            operation_id: id.to_owned(),
            record,
            etag: etag.clone(),
        })
    }

    /// Steps 7-10, given step 6's receipt: new work, so a requested
    /// cancellation refuses it before the suffix is called. Like
    /// `transferred` it uses the custody grant, before or after the
    /// handoff. A suffix failure is returned with the slot, the guard and
    /// every journal as they were, and a retry reads the same receipt
    /// again: T is never re-run, and nothing is released here.
    pub(super) fn after_transfer(
        &mut self,
        id: &str,
        suffix: &mut impl Suffix,
    ) -> Result<(), Error> {
        let receipt = self.transferred(id)?;
        self.adapter.check_after_transfer(false)?;
        suffix.after_transfer(&receipt)
    }

    /// DD-009 decision 23(a): the guard handoff, the last step of the entry
    /// point. With step 6's receipt read back ([`Self::transferred`]) and
    /// the owner checked again with no cancellation requested (the handoff
    /// is new work), the guard moves from `Held` to `WriteEnabled` by this
    /// operation. The successor's claim at E+1 then passes
    /// `check_write_enable`, while every other transfer still refuses
    /// (`check_transfer`) and so does this operation's own transfer grant:
    /// T never runs again. The slot, the reservation and custody of the
    /// guard stay held, and nothing is released here. A retry finds the
    /// guard write-enabled by this operation and writes nothing. A failed
    /// or unknown write is returned; until it lands the guard stays `Held`
    /// and no writer claims (fail closed).
    pub(super) fn hand_over(&mut self, id: &str) -> Result<TransferReceipt, Error> {
        let receipt = self.transferred(id)?;
        self.adapter.check_after_transfer(false)?;
        let owner = &self.adapter.owned.owner;
        self.adapter
            .guards
            .enable_writes(&owner.tenant, &owner.operation_id)
            .map_err(lifecycle)?;
        Ok(receipt)
    }
}
