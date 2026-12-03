//! DD-009 decision 23(e), slice E (E2): the exact landed gate.
//!
//! A transfer whose actuator attempt ended after it dispatched T leaves its
//! phase two `Reconciling`. Only that attempt holds the operation's fence,
//! so no later attempt may run any step of it (OD-002). [`settle`] settles
//! such a T for any attempt, through phase two's `settle`: one read of the
//! authority, judged by G4, and a seal to `TransferPrepared` only on G4's
//! exact `Landed`, through the same seal `reconcile` uses. It then reads the
//! sealed record back ([`super::sealed`]). That read is the only way a
//! resumer gets T's receipt, and `tenant_provisioning`'s `TransferLanded`
//! is made only from it.
//!
//! The settlement runs over [`Settler`], which reads the target's authority
//! and checks custody, and does nothing else. It never reserves, proves a
//! legacy step 4, retires a version or transfers, so a settlement cannot
//! issue T or any step before it. Custody is the operation's, not an
//! attempt's: the tenant's slot held by exactly this operation on exactly
//! this target (a requested cancellation does not stop a settlement,
//! FR-006), and the target's guard `Held` by it. No fence is needed and
//! none is granted.

use super::*;

/// The adapter of a resumer's settlement ([`settle`]): the production
/// authority read, and custody of a dispatched T by its lifecycle
/// operation. Every other adapter method refuses.
pub(in super::super) struct Settler<S> {
    authority: AuthorityAdapter,
    slots: S,
    guards: Guards,
    tenant: String,
    operation_id: String,
    target: TargetBinding,
}

#[cfg(test)]
impl<S> Settler<S> {
    pub(in super::super) fn new(
        authority: AuthorityAdapter,
        slots: S,
        guards: Guards,
        tenant: &str,
        operation_id: &str,
        target: TargetBinding,
    ) -> Self {
        Self {
            authority,
            slots,
            guards,
            tenant: tenant.to_owned(),
            operation_id: operation_id.to_owned(),
            target,
        }
    }
}

impl<S: LifecycleSlots> OfflineAdapter for Settler<S> {
    /// A settlement never reserves.
    fn reservation(&mut self, _: &OperationIntent, _: &str) -> Result<Reservation, Error> {
        Err(Error::Ownership)
    }

    /// No legacy step-4 proof exists here, so a legacy T is never sealed.
    fn safety(&mut self, _: &Reservation) -> Result<Safety, Error> {
        Err(Error::MissingProof)
    }

    fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error> {
        self.authority.authority(target)
    }

    /// Custody, for the seal of a T that landed (`settling`) and nothing
    /// else: the slot held by exactly this operation on exactly its target,
    /// then the guard `Held` by it.
    fn check_guard(&mut self, target: &TargetBinding, settling: bool) -> Result<(), Error> {
        if !settling {
            return Err(Error::Ownership);
        }
        if *target != self.target {
            return Err(Error::Binding);
        }
        check_holder(
            &self.slots,
            &self.tenant,
            &self.operation_id,
            &self.target,
            true,
        )?;
        self.guards
            .check_custody(&self.tenant, &self.operation_id)
            .map_err(lifecycle)
    }

    fn check_owner(&mut self, _: &Reservation, _: bool) -> Result<(), Error> {
        Err(Error::Ownership)
    }

    fn retire_authority(&mut self, _: &TargetBinding) -> Result<(), Error> {
        Err(Error::Ownership)
    }

    fn compare_exchange(
        &mut self,
        _: &TargetBinding,
        _: &Snapshot,
        _: &Record,
    ) -> Result<(), Error> {
        Err(Error::Ownership)
    }
}

/// One settlement of lifecycle transfer `operation_id`, accepted under
/// `principal`, holding `tenant`'s slot and bound to `target`.
pub(in crate::server) struct Settle<'a> {
    /// The production slot port (`Deployments::slots`).
    pub(in crate::server) slots: ControlSlots<'a>,
    /// The phase-two journal's store and prefix.
    pub(in crate::server) journal: (Arc<dyn ObjectStore>, String),
    /// The target's coordination store (its authority record and guard)
    /// and its identity (`store_id`).
    pub(in crate::server) authority: Arc<dyn ObjectStore>,
    pub(in crate::server) store_id: String,
    pub(in crate::server) tenant: String,
    pub(in crate::server) principal: String,
    pub(in crate::server) operation_id: String,
    pub(in crate::server) target: TargetBinding,
}

/// DD-009 decision 23(e), slice E (E2): settles the transfer's phase two
/// and returns its [`Stage`]: `Absent` (no work accepted one),
/// `NotDispatched`, or `Landed` read back from the sealed record, whether
/// this call sealed it or an earlier one did. A dispatched T is sealed only
/// on G4's exact `Landed`. Otherwise it stays unsealed and refuses: an
/// outcome not settled yet (an unretired version, or an authority that
/// cannot be read) `transfer_indeterminate`; a T that did not land (`Lost`)
/// or that the authority moved past (`Overtaken`) `transfer_refused`, as
/// does a reservation claim a newer reservation superseded (only `history`
/// reads such an operation). Never `Stage::Dispatched`.
pub(in crate::server) fn settle(run: Settle<'_>) -> Result<Stage, ApiError> {
    let Settle {
        slots,
        journal: (store, prefix),
        authority,
        store_id,
        tenant,
        principal,
        operation_id,
        target,
    } = run;
    let journal = OperationJournal::new(store, prefix).map_err(|error| refusal(error.into()))?;
    let id = phase_two_id(&principal, &operation_id, &target)?;
    if journal
        .status(&id)
        .map_err(|error| refusal(error.into()))?
        .is_none()
    {
        return Ok(Stage::Absent);
    }
    let mut driver = Driver {
        journal: &journal,
        adapter: Settler {
            authority: AuthorityAdapter::new(
                authority.clone(),
                &store_id,
                &target.authority_prefix,
            ),
            slots,
            guards: Guards::new(authority, &target.authority_prefix),
            tenant,
            operation_id: operation_id.clone(),
            target,
        },
    };
    let settled = driver.settle(&id, &operation_id).map_err(|error| match error {
        Error::Stale => refused(
            "a newer reservation of the target superseded this transfer's phase two, so its T is history only",
        ),
        error => refusal(error),
    })?;
    match settled {
        TransferHistory::NotDispatched => Ok(Stage::NotDispatched),
        TransferHistory::Landed => sealed(&journal, &id).map_err(refusal),
        TransferHistory::Lost => Err(refused(
            "T did not land and never can: the authority record at the transfer's epoch is another one, under a version T was not conditioned on",
        )),
        TransferHistory::Overtaken => Err(refused(
            "the authority record moved past the transfer's epoch without T's record, so whether T landed cannot be settled from it",
        )),
    }
}
