//! DD-009 S5 prefix: the lifecycle coordinator of a managed DD-009 target,
//! frozen steps 1-6 (offline, like phase two).
//!
//! - Step 1, [`own`]: the tenant's global lifecycle slot (the integrator's
//!   [`LifecycleSlots`] port) must be held by exactly this lifecycle
//!   operation on exactly this target, with no cancellation requested.
//!   Only then is the operation journal claimed for the actuator attempt
//!   (its fence) and the target guard held, bound to the guard version the
//!   slot recorded. A retry after the report was recorded and before T was
//!   dispatched ([`reown`]) re-checks that held guard instead of holding it
//!   again, so no barrier retires the version the report observed.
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
//! - Decision 23(a), the production entry point ([`transfer`]):
//!   `tenant-deployment work` on a lifecycle transfer runs step 1, then
//!   steps 2-6 over [`Managed`] wrapping the production [`AuthorityAdapter`]
//!   on the production slot port [`ControlSlots`] (CR-S5-L1), then the
//!   handoff. It is the only production constructor of [`Managed`]. The
//!   other production phase-two drivers are [`stage`]'s, over an adapter
//!   that reads and writes nothing (it reads a transfer's journal for its
//!   cancel and its status), and [`resume::settle`]'s (decision 23(e),
//!   slice E), over an adapter that reads the authority and checks custody
//!   and nothing else: it settles a T whose attempt ended after dispatching
//!   it, sealing only G4's exact `Landed`.

use std::sync::Arc;

use axum::http::StatusCode;
use sha2::{Digest, Sha256};

use super::super::{
    MAX_RECORD_BYTES, OperationError, OperationJournal, decode_record, validate_record,
};
use super::{Driver, Error, OfflineAdapter, Reservation, Safety, Snapshot, TransferHistory};
use crate::server::{
    ApiError,
    authority::{AuthorityError, AuthorityStore, Record},
    cloud_backup::{ObjectStore, StoreError, Target},
    control_state::{self, Objects},
    failover::api::{
        Acknowledgement, Intent, Mode, OperationIntent, OperationPhase, Status, TargetBinding,
        TerminalOutcome,
    },
    tenant_provisioning::{
        ActuatorStopped, Fence, Operations, TransferAcknowledgement,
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
/// granted. Only [`own`] and [`reown`] make one. A retained copy is
/// refused once another attempt takes the operation over, even if this
/// attempt later takes it back under a new fence.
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
    check_holder(
        slots,
        &owner.tenant,
        &owner.operation_id,
        &owner.target,
        settling,
    )
}

/// [`check_slot`] for lifecycle operation `operation_id` of `tenant` on
/// `target`, whichever attempt asks.
fn check_holder(
    slots: &impl LifecycleSlots,
    tenant: &str,
    operation_id: &str,
    target: &TargetBinding,
    settling: bool,
) -> Result<Slot, Error> {
    let slot = slots
        .slot(tenant)
        .map_err(|SlotUnavailable| Error::Lifecycle("lifecycle_slot_unavailable"))?
        .ok_or(Error::Lifecycle("lifecycle_slot_not_held"))?;
    if slot.tenant != tenant || slot.operation_id != operation_id {
        return Err(Error::Lifecycle("lifecycle_slot_foreign"));
    }
    if slot.target.as_ref() != Some(target) {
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

/// Step 1 again, for a retry of a transfer whose phase two recorded its
/// report and never dispatched T (`ReportReady`, `Acknowledged` or
/// `TransferPending`): the same slot check and journal claim as [`own`],
/// then only the owner-scoped transfer grant, read-only, which every
/// acting step re-checks anyway. The guard is not held again: holding a
/// held guard barriers the authority, which would retire the very version
/// the recorded report observed and prepare and dispatch are conditioned
/// on, so they would be `Stale` forever. Nothing is skipped: reserve's
/// claim barrier ran while this operation held the guard, a guard never
/// returns to `Held` once it moved on, and no compare-and-swap of this
/// operation exists before `Reconciling` is persisted, so the retry
/// continues exactly where the interrupted attempt stopped. A guard that
/// is absent, another operation's, write-enabled or released refuses.
fn reown(
    slots: &impl LifecycleSlots,
    operations: &Operations,
    objects: Arc<dyn ObjectStore>,
    owner: Owner,
) -> Result<Owned, Error> {
    check_slot(slots, &owner, false)?;
    let fence = operations
        .claim(&owner.operation_id, &owner.attempt, None)
        .map_err(lifecycle)?;
    Guards::new(objects, &owner.target.authority_prefix)
        .check_owner_transfer(
            operations,
            &OwnerTransfer {
                target: &owner.target.authority_prefix,
                tenant: &owner.tenant,
                operation_id: &owner.operation_id,
                fence: &fence,
            },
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
/// its own preconditions before each of its effects. A run ends Pending or
/// Complete ([`suffix::SuffixResult`]), never in a unit success. Slice E
/// runs the production suffix under suffix-only ownership instead
/// (`suffix`, ruling D1).
pub(super) trait Suffix {
    fn after_transfer(&mut self, receipt: &TransferReceipt) -> Result<suffix::SuffixResult, Error>;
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
    ) -> Result<suffix::SuffixResult, Error> {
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

// ------------------------------------------- decision 23: the entry point

/// DD-009 decision 23(a): the identity of a target's coordination store as
/// a transfer binds it (`TargetBinding.authority_store_id`). Every transfer
/// verb derives it here from the `--authority-target-file` it connects
/// with: the blob endpoint in canonical URL form (lower-case scheme and
/// host, no default port, no trailing slash; the account's
/// `https://{account}.blob.core.windows.net` when the target names none),
/// then `/` and the coordination container. With `authority_prefix` it
/// names exactly one authority record.
///
/// Review 69104bc4 F3: the connector sends every request under the
/// endpoint as written (`{endpoint}/{container}/{blob}`, parsed per
/// request), so the ID must name the location those requests reach. An
/// endpoint whose text, once joined, reaches another path than its
/// canonical form (a final backslash or space, which parsing the endpoint
/// alone drops) is refused rather than given another location's ID.
pub(in crate::server) fn store_id(target: &Target) -> Result<String, String> {
    let container = target
        .coordination_container
        .as_deref()
        .unwrap_or(&target.container);
    canonical_store(target, container).map(|(_, id)| id)
}

/// [`store_id`]'s location of `container` on `target`'s blob endpoint:
/// the canonical endpoint, and `{endpoint}/{container}`, under the same
/// one-path and length rules. DD-009 E7 item 0 amendment 2: a
/// `TrustedStoreScope` binds exactly this endpoint, so a scope's
/// `{endpoint}/{container}` is the store ID the transfer verbs derive.
pub(in crate::server) fn canonical_store(
    target: &Target,
    container: &str,
) -> Result<(String, String), String> {
    let endpoint = target.endpoint_url()?;
    let url = reqwest::Url::parse(&endpoint)
        .map_err(|_| "the authority endpoint must be an absolute URL".to_owned())?;
    let canonical = url.as_str().trim_end_matches('/');
    let id = format!("{canonical}/{container}");
    let joined = |base: &str| reqwest::Url::parse(&format!("{base}/")).map(String::from);
    if joined(&format!("{endpoint}/{container}")) != joined(&id) {
        return Err(format!(
            "the authority endpoint does not name one path: write it as {canonical}"
        ));
    }
    if id.len() > 512 || !id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the authority store's endpoint is too long to bind".to_owned());
    }
    Ok((canonical.to_owned(), id))
}

/// The phase-two intent of lifecycle transfer `operation_id` on `target`.
/// It names no diagnostics (the report is the authority observation's
/// alone), and its mode is a record only: the old writer is fenced by
/// E+1, never asked to stop.
fn transfer_intent(operation_id: &str, target: &TargetBinding) -> Intent {
    Intent {
        target: target.clone(),
        reason: format!("tenant-deployment transfer {operation_id}"),
        mode: Mode::Unplanned,
        diagnostics: None,
    }
}

/// The ID of lifecycle transfer `operation_id`'s one phase-two operation:
/// the phase-two journal's own ID for the lifecycle operation's
/// `principal`, keyed by the lifecycle operation.
pub(in crate::server) fn phase_two_id(
    principal: &str,
    operation_id: &str,
    target: &TargetBinding,
) -> Result<String, ApiError> {
    OperationIntent::accept(
        principal,
        operation_id,
        &transfer_intent(operation_id, target),
        None,
    )
    .map(|operation| operation.operation_id)
    .map_err(|_| refused("its phase-two intent is invalid"))
}

/// DD-009 decision 23(a): one `tenant-deployment work` invocation of a
/// lifecycle transfer, for [`transfer`]. The lifecycle operation
/// `operation_id`, accepted under `principal`, holds `tenant`'s slot and
/// bound `target`; `attempt` is this invocation's actuator attempt.
pub(in crate::server) struct TransferRun<'a> {
    /// The production slot port (`Deployments::slots`).
    pub(in crate::server) slots: ControlSlots<'a>,
    /// The lifecycle operation records: the journal step 1 claims.
    pub(in crate::server) operations: Operations,
    /// The phase-two journal's store and prefix.
    pub(in crate::server) journal: (Arc<dyn ObjectStore>, String),
    /// The target's coordination store (its authority record and guard)
    /// and its identity ([`store_id`]).
    pub(in crate::server) authority: Arc<dyn ObjectStore>,
    pub(in crate::server) store_id: String,
    pub(in crate::server) tenant: String,
    pub(in crate::server) operation_id: String,
    pub(in crate::server) principal: String,
    pub(in crate::server) attempt: String,
    pub(in crate::server) target: TargetBinding,
    /// What the operator acknowledged in the transfer request.
    pub(in crate::server) acknowledgement: TransferAcknowledgement,
}

/// What [`transfer`] did: T sealed, read back, and the guard handed over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Transferred {
    /// The phase-two operation, sealed `TransferPrepared`.
    pub(in crate::server) phase_two_id: String,
    /// The transfer receipt: the SHA-256 of the sealed phase-two record's
    /// exact bytes.
    pub(in crate::server) receipt: String,
    /// The authority epoch T moved to (E+1).
    pub(in crate::server) epoch: u64,
    /// The actuator fence step 1 claimed.
    pub(in crate::server) fence: Fence,
}

/// The phase-two transitions from `Accepted` to `TransferPrepared`.
const TRANSITIONS: usize = 7;

/// DD-009 decision 23(a): the production entry point of a managed
/// transfer, which `tenant-deployment work` runs for a lifecycle transfer.
/// Step 1 ([`own`]) claims the lifecycle operation for `run.attempt` (a
/// fresh attempt never takes over another's: `actuator_fence_unproven`,
/// OD-002) and holds the target's guard; a retry once the journal recorded
/// the report and before T was dispatched re-checks that guard instead
/// ([`reown`]), so the version the report observed is never retired under
/// it. Only then is the operation's one
/// phase-two operation accepted, and steps 2-6 drive it from wherever its
/// journal stands, over [`Managed`] wrapping the production
/// [`AuthorityAdapter`]: reserve (with the barrier), the report from one
/// observation, the request's acknowledgement (its report ID, epoch and
/// revision must be that report's; the controller binds the journal
/// generations and the principal), prepare, dispatch and the reconcile
/// seal. It ends with the guard handoff ([`Driver::hand_over`]) and the
/// sealed record read back. Nothing here releases the slot, the
/// reservation or custody of the guard, and a retry never re-runs T.
pub(in crate::server) fn transfer(run: TransferRun<'_>) -> Result<Transferred, ApiError> {
    let TransferRun {
        slots,
        operations,
        journal: (store, prefix),
        authority,
        store_id,
        tenant,
        operation_id,
        principal,
        attempt,
        target,
        acknowledgement,
    } = run;
    let journal = OperationJournal::new(store, prefix).map_err(|error| refusal(error.into()))?;
    let owner = Owner {
        tenant,
        operation_id: operation_id.clone(),
        attempt,
        target: target.clone(),
    };
    // A retry once the report is recorded keeps the version it observed.
    let reported = journal
        .status(&phase_two_id(&principal, &operation_id, &target)?)
        .map_err(|error| refusal(error.into()))?
        .is_some_and(|current| {
            matches!(
                current.status.phase,
                OperationPhase::ReportReady
                    | OperationPhase::Acknowledged
                    | OperationPhase::TransferPending
            )
        });
    let owned = if reported {
        reown(&slots, &operations, authority.clone(), owner)
    } else {
        own(&slots, &operations, authority.clone(), owner, None)
    }
    .map_err(refusal)?;
    let fence = owned.fence().clone();
    let accepted = journal
        .accept(
            &principal,
            &operation_id,
            &transfer_intent(&operation_id, &target),
        )
        .map_err(|error| refusal(error.into()))?;
    let id = accepted.intent.operation_id.clone();
    let managed = Managed {
        inner: AuthorityAdapter::new(authority.clone(), &store_id, &target.authority_prefix),
        slots,
        operations,
        guards: Guards::new(authority, &target.authority_prefix),
        owned,
    };
    let mut driver = Driver {
        journal: &journal,
        adapter: managed,
    };
    let owner = operation_id.as_str();
    let mut status = accepted.status.clone();
    // Each transition advances the phase or refuses.
    for _ in 0..TRANSITIONS {
        let generation = status.operation_generation.0;
        status = match status.phase {
            OperationPhase::Accepted => driver.reserve(&accepted, owner),
            OperationPhase::Reserved => driver.publish_report(&id, owner, generation),
            OperationPhase::ReportReady => {
                let ack = acknowledged(&principal, &acknowledgement, &status);
                driver.acknowledge(&id, owner, ack)
            }
            OperationPhase::Acknowledged => driver.prepare(&id, owner, generation),
            OperationPhase::TransferPending => driver.dispatch(&id, owner, generation),
            OperationPhase::Reconciling => driver.reconcile(&id, owner),
            OperationPhase::TransferPrepared => break,
            _ => Err(Error::Invalid),
        }
        .map_err(refusal)?;
    }
    let receipt = driver.hand_over(&id).map_err(refusal)?;
    let Stage::Landed {
        receipt: digest, ..
    } = sealed(&journal, &id).map_err(refusal)?
    else {
        return Err(refusal(Error::Invalid));
    };
    Ok(Transferred {
        phase_two_id: id,
        receipt: digest,
        epoch: receipt.record().epoch,
        fence,
    })
}

/// The request's acknowledgement of the report `status` holds: the
/// operator's report ID, epoch and revision, bound by the controller to
/// the lifecycle operation's principal and this journal's generations.
fn acknowledged(
    principal: &str,
    ack: &TransferAcknowledgement,
    status: &Status,
) -> Acknowledgement {
    Acknowledgement {
        actor: principal.to_owned(),
        report_id: ack.report_id.clone(),
        expected_epoch: ack.expected_epoch,
        expected_revision: ack.expected_revision.clone(),
        report_generation: status.report_generation,
        operation_generation: status.operation_generation,
        lifecycle_generation: status.lifecycle_generation,
    }
}

/// Phase-two operation `id`'s sealed `TransferPrepared` record, read back,
/// as [`Stage::Landed`]: T's epoch, the SHA-256 of the record's exact bytes
/// (decision 28's transfer receipt), whether T was headless (the record it
/// moved, the one its compare-and-swap was conditioned on, had no head:
/// decision 23(c)), and T's candidate record. Any other record is
/// `Invalid`.
fn sealed(journal: &OperationJournal, id: &str) -> Result<Stage, Error> {
    let name = journal.object_name(id)?;
    let blob = journal
        .store
        .get(&name, MAX_RECORD_BYTES)
        .map_err(|error| match error {
            StoreError::NotFound | StoreError::Unknown(_) => Error::Indeterminate,
            _ => Error::Journal(OperationError::Unavailable),
        })?;
    let record = decode_record(&blob.bytes)?;
    validate_record(&record, id)?;
    let (candidate, headless) = match (&record.status.terminal, &record.execution) {
        (Some(TerminalOutcome::TransferPrepared { .. }), Some(execution)) => (
            execution.candidate.as_ref().ok_or(Error::Invalid)?,
            execution
                .expected
                .as_ref()
                .ok_or(Error::Invalid)?
                .record
                .head
                .is_none(),
        ),
        _ => return Err(Error::Invalid),
    };
    Ok(Stage::Landed {
        epoch: candidate.epoch,
        receipt: format!("{:x}", Sha256::digest(&blob.bytes)),
        headless,
        record: Box::new(candidate.clone()),
    })
}

/// DD-009 decision 23(a): where a lifecycle transfer's phase two stands,
/// read from its journal alone ([`stage`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Stage {
    /// No phase-two operation exists: no `work` accepted one.
    Absent,
    /// Its phase-two operation never dispatched T.
    NotDispatched,
    /// T was dispatched (`Reconciling`) and its outcome is not settled.
    Dispatched,
    /// T landed and is sealed: the epoch it moved to, the transfer receipt
    /// (the SHA-256 of the sealed record's exact bytes), whether T was
    /// headless (the record it moved had no head: decision 23(c)), and T's
    /// candidate record (E+1, base frozen, no writer), which step 7 binds
    /// to, never T's version.
    Landed {
        epoch: u64,
        receipt: String,
        headless: bool,
        record: Box<Record>,
    },
}

impl Stage {
    /// T may have been issued, so nothing may seal the operation
    /// cancelled (decision 13: nothing goes back past T).
    pub(in crate::server) fn dispatched(&self) -> bool {
        matches!(self, Self::Dispatched | Self::Landed { .. })
    }

    pub(in crate::server) fn name(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::NotDispatched => "not_dispatched",
            Self::Dispatched => "dispatched",
            Self::Landed { .. } => "landed",
        }
    }
}

/// Reads nothing: [`stage`] settles a transfer's history from its journal
/// alone, so a dispatched T stays unsettled (`Indeterminate`) instead of
/// being guessed from an authority it never reads.
struct Unread;

impl OfflineAdapter for Unread {
    fn reservation(&mut self, _: &OperationIntent, _: &str) -> Result<Reservation, Error> {
        Err(Error::Indeterminate)
    }

    fn safety(&mut self, _: &Reservation) -> Result<Safety, Error> {
        Err(Error::Indeterminate)
    }

    fn authority(&mut self, _: &TargetBinding) -> Result<Snapshot, Error> {
        Err(Error::Indeterminate)
    }

    fn check_guard(&mut self, _: &TargetBinding, _: bool) -> Result<(), Error> {
        Err(Error::Indeterminate)
    }

    fn check_owner(&mut self, _: &Reservation, _: bool) -> Result<(), Error> {
        Err(Error::Indeterminate)
    }

    fn retire_authority(&mut self, _: &TargetBinding) -> Result<(), Error> {
        Err(Error::Indeterminate)
    }

    fn compare_exchange(
        &mut self,
        _: &TargetBinding,
        _: &Snapshot,
        _: &Record,
    ) -> Result<(), Error> {
        Err(Error::Indeterminate)
    }
}

/// DD-009 decision 23(a): lifecycle transfer `operation_id`'s phase two
/// (accepted under `principal`, on `target`), read-only from the journal
/// at `prefix` in `store` through `history` (G4). It reads no authority
/// and writes nothing. A transfer's cancel and its seal read it: only
/// [`Stage::Absent`] and [`Stage::NotDispatched`] may seal `Cancelled`.
pub(in crate::server) fn stage(
    store: Arc<dyn ObjectStore>,
    prefix: &str,
    principal: &str,
    operation_id: &str,
    target: &TargetBinding,
) -> Result<Stage, ApiError> {
    let journal = OperationJournal::new(store, prefix).map_err(|error| refusal(error.into()))?;
    let id = phase_two_id(principal, operation_id, target)?;
    let Some(current) = journal.status(&id).map_err(|error| refusal(error.into()))? else {
        return Ok(Stage::Absent);
    };
    let mut reader = Driver {
        journal: &journal,
        adapter: Unread,
    };
    match reader.history(&id) {
        Ok(TransferHistory::NotDispatched) => Ok(Stage::NotDispatched),
        Ok(TransferHistory::Landed) => sealed(&journal, &id).map_err(refusal),
        // `Unread` answers no authority read, which only the history of a
        // dispatched (`Reconciling`) operation makes.
        Err(Error::Indeterminate) if current.status.phase == OperationPhase::Reconciling => {
            Ok(Stage::Dispatched)
        }
        Ok(TransferHistory::Lost | TransferHistory::Overtaken) | Err(_) => {
            Err(refusal(Error::Indeterminate))
        }
    }
}

/// DD-009 decision 23(a): [`stage`]'s [`Stage::Landed`], but only while it
/// is current authority (review F2): lifecycle transfer `operation_id`'s
/// phase two sealed `TransferPrepared`, owned by that operation, under its
/// exact reservation claim, present, unchanged and superseded by no newer
/// generation. A settled replay answers from this, never from history
/// alone: a superseded claim is `Stale` (`transfer_acknowledgement_mismatch`),
/// a missing, foreign or corrupt one is refused, and so is any phase but a
/// sealed T. Read-only like [`stage`]: it reads no authority and writes
/// nothing.
pub(in crate::server) fn landed(
    store: Arc<dyn ObjectStore>,
    prefix: &str,
    principal: &str,
    operation_id: &str,
    target: &TargetBinding,
) -> Result<Stage, ApiError> {
    let journal = OperationJournal::new(store, prefix).map_err(|error| refusal(error.into()))?;
    let id = phase_two_id(principal, operation_id, target)?;
    let mut reader = Driver {
        journal: &journal,
        adapter: Unread,
    };
    // `Unread` answers no authority read, so only a sealed T settles here.
    match reader.settle(&id, operation_id).map_err(refusal)? {
        TransferHistory::Landed => sealed(&journal, &id).map_err(refusal),
        _ => Err(refusal(Error::Invalid)),
    }
}

/// DD-009 decision 23(a): lifecycle transfer `operation_id`'s phase two for
/// the CLI status: its operation ID, its [`Stage`] (with T's epoch and the
/// transfer receipt once it landed) and the status its journal holds
/// (phase, report, acknowledgement and terminal outcome). Read-only.
pub(in crate::server) fn view(
    store: Arc<dyn ObjectStore>,
    prefix: &str,
    principal: &str,
    operation_id: &str,
    target: &TargetBinding,
) -> Result<serde_json::Value, ApiError> {
    let journal =
        OperationJournal::new(store.clone(), prefix).map_err(|error| refusal(error.into()))?;
    let id = phase_two_id(principal, operation_id, target)?;
    let status = journal
        .status(&id)
        .map_err(|error| refusal(error.into()))?
        .map(|accepted| accepted.status);
    let stage = stage(store, prefix, principal, operation_id, target)?;
    let (epoch, receipt) = match &stage {
        Stage::Landed { epoch, receipt, .. } => (Some(*epoch), Some(receipt.clone())),
        _ => (None, None),
    };
    Ok(serde_json::json!({
        "phase_two_operation_id": id,
        "stage": stage.name(),
        "epoch": epoch,
        "receipt_digest": receipt,
        "status": status,
    }))
}

/// DD-009 decision 23(a): a phase-two refusal as the transfer verbs report
/// it. The lifecycle owner's own codes pass through.
fn refusal(error: Error) -> ApiError {
    match error {
        Error::Lifecycle(code) => lifecycle_refusal(code),
        Error::Acknowledgement | Error::Stale => ApiError::new(
            StatusCode::CONFLICT,
            "transfer_acknowledgement_mismatch",
            "the acknowledged loss report does not describe the authority record now (it changed after transfer-report, or the request quotes another report), so T was not sent; read the operation's status, and if T was not dispatched, cancel the transfer and submit a new one from a fresh transfer-report",
        ),
        Error::Indeterminate
        | Error::Journal(OperationError::Indeterminate | OperationError::Unavailable) => {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "transfer_indeterminate",
                "a transfer step's outcome is unknown or its store is unavailable; read the operation's status before anything else, because T may have been dispatched",
            )
        }
        Error::MissingProof => refused(
            "a record it needs is missing: the authority record, or this transfer's reservation claim",
        ),
        Error::Binding => {
            refused("the authority, its reservation claim or the request names another target")
        }
        Error::Ownership => refused("its phase-two operation is owned by another operation"),
        Error::Generation => refused("its phase-two operation moved to another generation"),
        Error::Conflict | Error::Journal(OperationError::Conflict) => {
            refused("the authority record or its phase-two journal changed concurrently")
        }
        Error::Invalid | Error::Journal(OperationError::Invalid | OperationError::Corrupt) => {
            refused("its phase-two journal or the authority record is invalid")
        }
    }
}

fn refused(reason: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "transfer_refused",
        format!(
            "the transfer was refused: {reason}; read the operation's status before anything else"
        ),
    )
}

/// A lifecycle owner check's code with an operator's message.
fn lifecycle_refusal(code: &'static str) -> ApiError {
    let message = match code {
        "lifecycle_slot_unavailable" => {
            "the tenant's lifecycle slot could not be read; retry once the control state is reachable"
        }
        "lifecycle_slot_not_held" => "the operation does not hold the tenant's lifecycle slot",
        "lifecycle_slot_foreign" => "another operation holds the tenant's lifecycle slot",
        "lifecycle_target_mismatch" => {
            "the operation's reservation binds another target or lifecycle generation"
        }
        "lifecycle_cancellation_requested" => {
            "cancellation was requested, so the transfer takes no new step"
        }
        "actuator_fence_unproven" => {
            "another work attempt claimed this transfer and only it may continue (OD-002); if T was not dispatched, cancel the transfer and submit a new one"
        }
        "actuator_fence_stale" => "another work attempt took this transfer over",
        "lifecycle_transfer_write_enabled" => {
            "writes are enabled on the target, so no transfer is admitted"
        }
        "operation_suffix_only" => {
            "T landed and the transfer's suffix owns the operation, so no step up to T runs again"
        }
        _ => "the transfer's lifecycle owner check refused it; read the operation's status",
    };
    let status = if code.ends_with("_unavailable") || code.ends_with("_indeterminate") {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::CONFLICT
    };
    ApiError::new(status, code, message)
}

// DD-009 slice E (E2): the exact landed gate, a resumer's settlement of a
// dispatched T.
#[path = "failover_lifecycle_resume.rs"]
pub(in crate::server) mod resume;

// DD-009 slice E: the production suffix of a managed transfer (steps 7-10),
// behind its facade.
#[path = "failover_suffix.rs"]
pub(in crate::server) mod suffix;
