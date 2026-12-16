//! design-tenant-provisioning ITEM-007: the durable target lifecycle guard.
//!
//! One object, `{prefix}lifecycle-guard.json`, beside `authority.json` in a
//! dedicated target's coordination store. While a managed lifecycle
//! operation holds it, neither a manual (`failover execute`) nor an
//! automatic failover may transfer the target's authority, and no writer
//! may claim the authority at startup: the target stays unwritable until
//! the operation has validated it and enables writes (`write_enabled`,
//! which still refuses a transfer). Only the holding operation moves it
//! forward (`held -> write_enabled -> released`, or `held -> released`); a
//! released guard may be held by a later operation. Every write is a
//! compare-and-swap, and every check fails closed: an unreadable or invalid
//! guard refuses like a held one.
//!
//! A transfer or claim reads the authority, then checks the guard, then
//! writes the authority conditioned on the version it read, so one that
//! passed its check just before a hold can still be in flight. A hold
//! therefore only succeeds once it has rewritten the authority unchanged
//! ([`AuthorityStore::barrier`]): every version read before the hold is
//! retired and such a write loses its compare-and-swap, while anything
//! that reads later sees the hold. Until the barrier is proven the hold
//! fails, leaving the guard held (fail closed); retrying it repeats the
//! barrier. The rewrite keeps the record, so failover reports stay valid;
//! a serving writer's in-flight head advance loses once and must rebase.
//! This orders writes to the coordination store only; it fences nothing
//! outside it (no ARM or replica effect).
//!
//! Not covered (see the PRD, section 15): a writer that already serves is
//! not stopped by a later hold, so the holder must hold before it starts
//! the writer. Generated installer delivery holds the initially absent
//! guard before creating authority and enables claims only after readback.
//! This is not evidence of serving readiness or tenant activation.
//!
//! DD-009 S5 G2: the holder's own transfer never releases the guard. It is
//! admitted only by [`Guards::check_owner_transfer`], which needs the exact
//! target, the holding operation and that operation's current actuator
//! fence; `check_transfer` keeps refusing everyone, the holder included.
//!
//! DD-009 decision 23(a): after its T the holder hands the target over
//! (`enable_writes`), so the successor can claim at E+1, and keeps custody
//! through [`Guards::check_owner_after_transfer`], which also admits its
//! write-enabled guard. No grant admits a transfer once writes are enabled.
//!
//! DD-009 E7 packet R: once a suffix owner is installed
//! (`take_over_suffix`), only its fenced `handoff_suffix` enables writes;
//! the generic `hold` and `enable_writes` refuse
//! `lifecycle_guard_suffix_owned` (owner review R-F1).

use super::*;
use crate::server::authority::AuthorityStore;

pub(in crate::server) const OBJECT: &str = "lifecycle-guard.json";
const SCHEMA: &str = "vlite.lifecycle-guard/1";
const MAX_GUARD_BYTES: u64 = 4 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::server) enum State {
    /// No transfer, no writer claim.
    Held,
    /// Validated: a writer may claim; still no transfer.
    WriteEnabled,
    /// The operation ended; nothing is refused.
    Released,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Guard {
    schema: String,
    pub(in crate::server) tenant: String,
    pub(in crate::server) operation_id: String,
    pub(in crate::server) state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suffix_owner: Option<control_state::ResourceOwner>,
}

/// Why a guard check refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Refusal {
    Reserved,
    WriteDisabled,
    Unavailable,
    Invalid,
}

impl Refusal {
    pub(in crate::server) fn code(self) -> &'static str {
        match self {
            Self::Reserved => "lifecycle_reserved",
            Self::WriteDisabled => "lifecycle_write_disabled",
            Self::Unavailable => "lifecycle_guard_unavailable",
            Self::Invalid => "lifecycle_guard_invalid",
        }
    }

    pub(in crate::server) fn message(self) -> &'static str {
        match self {
            Self::Reserved => {
                "a managed lifecycle operation holds this target; authority cannot be transferred"
            }
            Self::WriteDisabled => {
                "a managed lifecycle operation has not enabled writes on this target"
            }
            Self::Unavailable => "the lifecycle guard could not be read",
            Self::Invalid => "the lifecycle guard is invalid",
        }
    }

    fn error(self) -> ApiError {
        let status = match self {
            Self::Reserved | Self::WriteDisabled => StatusCode::CONFLICT,
            Self::Unavailable | Self::Invalid => StatusCode::SERVICE_UNAVAILABLE,
        };
        ApiError::new(status, self.code(), self.message())
    }
}

#[cfg(test)]
thread_local! {
    /// The step [`on_guard_checked_for_test`] armed on this thread.
    static GUARD_CHECKED: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `step` once, on this thread, in the next [`Guards::move_to`] after
/// its final holder and transition check and before its write: a
/// concurrent transition landing between the two, deterministically
/// (DD-009 E7 item 9, ruling 1).
#[cfg(test)]
fn on_guard_checked_for_test(step: Option<Box<dyn FnMut()>>) {
    GUARD_CHECKED.set(step);
}

#[cfg(test)]
fn guard_checked_for_test() {
    if let Some(mut step) = GUARD_CHECKED.take() {
        step();
    }
}

/// The guard object of one coordination prefix.
pub(in crate::server) struct Guards {
    store: Arc<dyn ObjectStore>,
    name: String,
}

/// DD-009 S5 G2: a holder asking to transfer its own target. Every field
/// must match: the exact target (the coordination prefix the guard lives
/// under), the tenant and lifecycle operation holding the guard, and the
/// full actuator fence (attempt and generation) that operation's journal
/// holds now.
pub(in crate::server) struct OwnerTransfer<'a> {
    pub(in crate::server) target: &'a str,
    pub(in crate::server) tenant: &'a str,
    pub(in crate::server) operation_id: &'a str,
    pub(in crate::server) fence: &'a Fence,
}

impl Guards {
    pub(in crate::server) fn new(store: Arc<dyn ObjectStore>, prefix: &str) -> Self {
        Self {
            store,
            name: format!("{prefix}{OBJECT}"),
        }
    }

    /// The guard beside `authority`'s record.
    pub(in crate::server) fn of(authority: &AuthorityStore) -> Self {
        Self::new(authority.objects(), authority.prefix())
    }

    fn read(&self) -> Result<Option<(Guard, String)>, Refusal> {
        let blob = match self.store.get(&self.name, MAX_GUARD_BYTES) {
            Ok(blob) => blob,
            Err(StoreError::NotFound) => return Ok(None),
            Err(StoreError::TooLarge) => return Err(Refusal::Invalid),
            Err(_) => return Err(Refusal::Unavailable),
        };
        let guard: Guard = serde_json::from_slice(&blob.bytes).map_err(|_| Refusal::Invalid)?;
        if guard.schema != SCHEMA
            || !is_hex(&guard.tenant, 32)
            || !is_hex(&guard.operation_id, 32)
            || guard.suffix_owner.as_ref().is_some_and(|owner| {
                !owner.follows(None) || owner.operation_id != guard.operation_id
            })
        {
            return Err(Refusal::Invalid);
        }
        Ok(Some((guard, blob.etag)))
    }

    /// Manual or automatic authority transfer: refused unless no guard
    /// exists or it is released.
    pub(in crate::server) fn check_transfer(&self) -> Result<(), Refusal> {
        match self.read()? {
            Some((guard, _)) if guard.state != State::Released => Err(Refusal::Reserved),
            _ => Ok(()),
        }
    }

    /// A writer's authority claim: refused while the guard is held.
    pub(in crate::server) fn check_write_enable(&self) -> Result<(), Refusal> {
        match self.read()? {
            Some((guard, _)) if guard.state == State::Held => Err(Refusal::WriteDisabled),
            _ => Ok(()),
        }
    }

    /// DD-009 S5 G2: the holding lifecycle operation's own transfer.
    /// [`Self::check_transfer`] refuses every caller while the guard is
    /// held, the holder included, so a holder that must transfer would
    /// otherwise have to release first and open a window for any other
    /// transfer. This admits only the holder, and only while it holds: the
    /// guard must be held (not write-enabled, not released) by exactly
    /// `owner`'s tenant and operation under exactly `owner.target`, and the
    /// operation's journal must still be held by `owner.fence`, attempt and
    /// generation ([`Operations::holds`]). It only reads, so the guard is
    /// never released to transfer; a second read proves the guard version
    /// did not change across the fence check. Like `check_transfer` it is a
    /// point-in-time admission: the caller's transfer CAS stays conditioned
    /// on the authority version it read, and a hold or reservation barrier
    /// landing later still retires that version.
    pub(in crate::server) fn check_owner_transfer(
        &self,
        operations: &Operations,
        owner: &OwnerTransfer<'_>,
    ) -> Result<(), ApiError> {
        self.check_owner(operations, owner, false)
    }

    /// DD-009 decision 23(a): the holder's custody after its T, for the
    /// steps that only follow a sealed T (reading its receipt, the guard
    /// handoff and the suffix). It is [`Self::check_owner_transfer`], the
    /// same exact target, holder, current fence and unchanged guard
    /// version, except that it also admits the holder's write-enabled
    /// guard, which the handoff makes so that the successor can claim at
    /// E+1. It grants no transfer: every step up to and including T keeps
    /// the transfer grant, which refuses a write-enabled guard.
    pub(in crate::server) fn check_owner_after_transfer(
        &self,
        operations: &Operations,
        owner: &OwnerTransfer<'_>,
    ) -> Result<(), ApiError> {
        self.check_owner(operations, owner, true)
    }

    /// The owner grants. `after_transfer` admits a write-enabled guard too.
    fn check_owner(
        &self,
        operations: &Operations,
        owner: &OwnerTransfer<'_>,
        after_transfer: bool,
    ) -> Result<(), ApiError> {
        if self.name != format!("{}{OBJECT}", owner.target) {
            return Err(conflict(
                "lifecycle_transfer_target_mismatch",
                "the transfer names another target than this lifecycle guard's",
            ));
        }
        let (current, version) = self.held_by(owner.tenant, owner.operation_id, after_transfer)?;
        operations.holds(owner.operation_id, owner.fence)?;
        match self.read().map_err(Refusal::error)? {
            Some((now, now_version)) if now == current && now_version == version => Ok(()),
            _ => Err(conflict(
                "lifecycle_guard_conflict",
                "the lifecycle guard changed concurrently; read it and retry",
            )),
        }
    }

    /// DD-009 decision 23(e), slice E (E2): custody of a dispatched T by its
    /// lifecycle operation, for a resumer that holds no fence of it: the
    /// guard `Held` (the handoff follows the seal) by exactly `tenant`'s
    /// operation `operation_id`. It only reads. It admits no transfer,
    /// handoff or other new step: only sealing a T that landed asks for it.
    pub(in crate::server) fn check_custody(
        &self,
        tenant: &str,
        operation_id: &str,
    ) -> Result<(), ApiError> {
        self.held_by(tenant, operation_id, false).map(drop)
    }

    /// The guard and its version, held by `tenant`'s operation
    /// `operation_id`: `Held`, or also `WriteEnabled` when `after_transfer`.
    fn held_by(
        &self,
        tenant: &str,
        operation_id: &str,
        after_transfer: bool,
    ) -> Result<(Guard, String), ApiError> {
        let held = guard(tenant, operation_id, State::Held)?;
        let (current, version) = self.read().map_err(Refusal::error)?.ok_or_else(not_held)?;
        if current.tenant != held.tenant || current.operation_id != held.operation_id {
            return Err(if current.state == State::Released {
                not_held()
            } else {
                conflict(
                    "lifecycle_guard_held",
                    "another operation holds this target's lifecycle guard",
                )
            });
        }
        match current.state {
            State::Held => {}
            State::WriteEnabled if after_transfer => {}
            State::WriteEnabled => {
                return Err(conflict(
                    "lifecycle_transfer_write_enabled",
                    "writes are enabled on this target; its holder can no longer transfer it",
                ));
            }
            State::Released => return Err(ended()),
        }
        Ok((current, version))
    }

    pub(in crate::server) fn current(&self) -> Result<Option<Guard>, ApiError> {
        Ok(self.read().map_err(Refusal::error)?.map(|(guard, _)| guard))
    }

    /// Holds the target for `operation_id` (idempotent).
    pub(in crate::server) fn hold(
        &self,
        tenant: &str,
        operation_id: &str,
    ) -> Result<Guard, ApiError> {
        let held = self.move_to(tenant, operation_id, State::Held)?;
        self.retire_authority(held)
    }

    /// The hold's barrier (see the module notes), then proof that the hold
    /// survived it. The operation's guard only moves forward and is never
    /// deleted, so finding it still exactly held after the barrier means
    /// it was held throughout; anything else (its own release or fence,
    /// possibly followed by another operation's hold, or a concurrent
    /// advance) fails the hold closed.
    fn retire_authority(&self, held: Guard) -> Result<Guard, ApiError> {
        let prefix = self.name.strip_suffix(OBJECT).unwrap_or("");
        AuthorityStore::new(self.store.clone(), prefix.to_owned()).barrier()?;
        match self.read().map_err(Refusal::error)? {
            Some((current, _)) if current == held => Ok(held),
            Some((current, _))
                if current.tenant == held.tenant
                    && current.operation_id == held.operation_id
                    && current.state == State::Released =>
            {
                Err(ended())
            }
            Some((current, _)) if current.operation_id != held.operation_id => Err(conflict(
                "lifecycle_guard_held",
                "another operation holds this target's lifecycle guard",
            )),
            _ => Err(conflict(
                "lifecycle_guard_conflict",
                "the lifecycle guard changed concurrently; read it and retry",
            )),
        }
    }

    /// Allows the writer claim once the operation validated the target.
    pub(in crate::server) fn enable_writes(
        &self,
        tenant: &str,
        operation_id: &str,
    ) -> Result<Guard, ApiError> {
        self.move_to(tenant, operation_id, State::WriteEnabled)
    }

    /// Ends the hold (idempotent).
    pub(in crate::server) fn release(
        &self,
        tenant: &str,
        operation_id: &str,
    ) -> Result<Guard, ApiError> {
        self.move_to(tenant, operation_id, State::Released)
    }

    /// Ends an operation whose hold may still be in flight. The hold was
    /// durably bound to one guard version, `bound` (`None`: absence), and
    /// every hold write is conditioned on exactly that version
    /// ([`Self::hold_bound`]). This releases the operation's own guard if
    /// the hold landed; supersedes the bound version with this operation's
    /// `released` guard if it is still current; and otherwise writes
    /// nothing, since the bound version is gone for good (the guard object
    /// is never deleted and versions are never reused), so the hold can no
    /// longer land. Never touches another operation's guard. A write whose
    /// outcome is unknown fences nothing (retry it).
    pub(in crate::server) fn fence(
        &self,
        tenant: &str,
        operation_id: &str,
        bound: Option<&str>,
    ) -> Result<(), ApiError> {
        let next = guard(tenant, operation_id, State::Released)?;
        match self.read().map_err(Refusal::error)? {
            Some((current, _)) if current == next => Ok(()),
            // The hold landed: release it.
            Some((current, etag))
                if current.tenant == tenant && current.operation_id == operation_id =>
            {
                self.write(&next, Cond::Match(&etag)).map(drop)
            }
            // The bound version is still current: supersede it.
            None if bound.is_none() => self.write(&next, Cond::Create).map(drop),
            Some((_, etag)) if bound == Some(etag.as_str()) => {
                self.write(&next, Cond::Match(&etag)).map(drop)
            }
            // Superseded already: a hold conditioned on it cannot land.
            _ => Ok(()),
        }
    }

    /// The current guard and its version, to bind a hold to (`None`:
    /// absent).
    pub(in crate::server) fn version(&self) -> Result<Option<(Guard, String)>, ApiError> {
        self.read().map_err(Refusal::error)
    }

    /// Holds the target for `operation_id` over exactly the `bound` version
    /// (`None`: absence) and never a later one, so a hold resumed after its
    /// operation was fenced cannot acquire a successor's guard. Idempotent
    /// for the holder; the bound version must be absent or released.
    pub(in crate::server) fn hold_bound(
        &self,
        tenant: &str,
        operation_id: &str,
        bound: Option<&str>,
    ) -> Result<Guard, ApiError> {
        let next = guard(tenant, operation_id, State::Held)?;
        if let Some((current, _)) = self.read().map_err(Refusal::error)?
            && current.tenant == tenant
            && current.operation_id == operation_id
        {
            return match current.state {
                State::Released => Err(ended()),
                State::Held => self.retire_authority(current),
                State::WriteEnabled => Ok(current),
            };
        }
        let cond = match bound {
            None => Cond::Create,
            Some(etag) => Cond::Match(etag),
        };
        let held = self.write(&next, cond)?;
        self.retire_authority(held)
    }

    fn write(&self, next: &Guard, cond: Cond<'_>) -> Result<Guard, ApiError> {
        let bytes = serde_json::to_vec(next).map_err(|_| state_invalid())?;
        match self.store.put(&self.name, &bytes, cond) {
            Ok(_) => Ok(next.clone()),
            Err(StoreError::Conflict) => Err(conflict(
                "lifecycle_guard_conflict",
                "the lifecycle guard changed concurrently; read it and retry",
            )),
            Err(StoreError::Unknown(_)) => Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lifecycle_guard_indeterminate",
                "the lifecycle guard write outcome is unknown; retry the same transition",
            )),
            Err(_) => Err(Refusal::Unavailable.error()),
        }
    }

    fn move_to(&self, tenant: &str, operation_id: &str, to: State) -> Result<Guard, ApiError> {
        let next = guard(tenant, operation_id, to)?;
        let current = self.read().map_err(Refusal::error)?;
        let cond = match &current {
            None if to == State::Held => Cond::Create,
            None => return Err(not_held()),
            Some((guard, etag)) if guard.tenant == tenant && guard.operation_id == operation_id => {
                // Owner review R-F1: these transitions are unfenced, so once a
                // suffix owner is installed only its fenced handoff enables
                // writes; the terminal release still ends the operation.
                if guard.suffix_owner.is_some() && to != State::Released {
                    return Err(conflict(
                        "lifecycle_guard_suffix_owned",
                        "a suffix owner holds this lifecycle guard; only its fenced handoff enables writes",
                    ));
                }
                if guard.state == to {
                    return Ok(next);
                }
                let forward = matches!(
                    (guard.state, to),
                    (State::Held, State::WriteEnabled)
                        | (State::Held | State::WriteEnabled, State::Released)
                );
                if !forward {
                    return Err(if guard.state == State::Released {
                        ended()
                    } else {
                        conflict(
                            "lifecycle_guard_backwards",
                            "the lifecycle guard only moves forward",
                        )
                    });
                }
                Cond::Match(etag)
            }
            Some((guard, etag)) if guard.state == State::Released && to == State::Held => {
                Cond::Match(etag)
            }
            Some((guard, _)) if guard.state == State::Released => return Err(not_held()),
            Some(_) => {
                return Err(conflict(
                    "lifecycle_guard_held",
                    "another operation holds this target's lifecycle guard",
                ));
            }
        };
        #[cfg(test)]
        guard_checked_for_test();
        self.write(&next, cond)
    }
}

fn guard(tenant: &str, operation_id: &str, state: State) -> Result<Guard, ApiError> {
    if !is_hex(tenant, 32) || !is_hex(operation_id, 32) {
        return Err(invalid("tenant and operation IDs must be 32 lowercase hex"));
    }
    Ok(Guard {
        schema: SCHEMA.to_owned(),
        tenant: tenant.to_owned(),
        operation_id: operation_id.to_owned(),
        state,
        suffix_owner: None,
    })
}

fn not_held() -> ApiError {
    conflict(
        "lifecycle_guard_not_held",
        "this operation does not hold the target's lifecycle guard",
    )
}

/// DD-009 E7 packet R: the guard helper behind E5's handoff port.
#[path = "guard_suffix.rs"]
mod suffix;

#[cfg(test)]
pub(in crate::server) mod tests {
    use super::*;
    use crate::server::authority::{AuthorityError, Observed};
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};

    pub(in crate::server) const OPERATION: &str = "0123456789abcdef0123456789abcdef";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    pub(in crate::server) const TENANT: &str = "00112233445566778899aabbccddeeff";
    const NAME: &str = "test/lifecycle-guard.json";

    /// Holds the guard under `prefix` (and enables writes if asked).
    pub(in crate::server) fn held(memory: &Arc<Memory>, prefix: &str, write_enabled: bool) {
        let guards = Guards::new(memory.clone(), prefix);
        guards.hold(TENANT, OPERATION).unwrap();
        if write_enabled {
            guards.enable_writes(TENANT, OPERATION).unwrap();
        }
    }

    fn guards(memory: &Arc<Memory>) -> Guards {
        Guards::new(memory.clone(), "test/")
    }

    #[test]
    fn a_hold_refuses_transfer_and_claim_until_released() {
        let memory = Arc::new(Memory::default());
        let guards = guards(&memory);
        assert_eq!(guards.current().unwrap(), None);
        assert_eq!(guards.check_transfer(), Ok(()));
        assert_eq!(guards.check_write_enable(), Ok(()));

        let held = guards.hold(TENANT, OPERATION).unwrap();
        assert_eq!(held.state, State::Held);
        assert_eq!(guards.hold(TENANT, OPERATION).unwrap(), held);
        assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
        assert_eq!(guards.check_write_enable(), Err(Refusal::WriteDisabled));

        guards.enable_writes(TENANT, OPERATION).unwrap();
        assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
        assert_eq!(guards.check_write_enable(), Ok(()));

        guards.release(TENANT, OPERATION).unwrap();
        guards.release(TENANT, OPERATION).unwrap();
        assert_eq!(guards.check_transfer(), Ok(()));
        assert_eq!(guards.check_write_enable(), Ok(()));
        // A later operation may hold the released target again.
        guards.hold(TENANT, OTHER).unwrap();
        assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
    }

    #[test]
    fn only_the_holder_moves_it_and_only_forward() {
        let memory = Arc::new(Memory::default());
        let guards = guards(&memory);
        assert_eq!(
            guards.enable_writes(TENANT, OPERATION).unwrap_err().code,
            "lifecycle_guard_not_held"
        );
        assert_eq!(
            guards.release(TENANT, OPERATION).unwrap_err().code,
            "lifecycle_guard_not_held"
        );
        guards.hold(TENANT, OPERATION).unwrap();
        for (result, code) in [
            (guards.hold(TENANT, OTHER), "lifecycle_guard_held"),
            (guards.enable_writes(TENANT, OTHER), "lifecycle_guard_held"),
            (guards.release(TENANT, OTHER), "lifecycle_guard_held"),
            (guards.release(OTHER, OPERATION), "lifecycle_guard_held"),
        ] {
            assert_eq!(result.unwrap_err().code, code);
        }
        guards.enable_writes(TENANT, OPERATION).unwrap();
        assert_eq!(
            guards.hold(TENANT, OPERATION).unwrap_err().code,
            "lifecycle_guard_backwards"
        );
        guards.release(TENANT, OPERATION).unwrap();
        // An ended operation cannot hold or enable again; nor can another
        // operation enable or release a guard it never held.
        for result in [
            guards.hold(TENANT, OPERATION),
            guards.enable_writes(TENANT, OPERATION),
        ] {
            assert_eq!(result.unwrap_err().code, "operation_terminal");
        }
        for result in [
            guards.enable_writes(TENANT, OTHER),
            guards.release(TENANT, OTHER),
        ] {
            assert_eq!(result.unwrap_err().code, "lifecycle_guard_not_held");
        }
        assert_eq!(guards.check_transfer(), Ok(()));
        assert_eq!(
            guards.hold("not-hex", OTHER).unwrap_err().code,
            "operation_request_invalid"
        );
    }

    #[test]
    fn writes_are_compare_and_swap() {
        let memory = Arc::new(Memory::default());
        let guards = guards(&memory);
        let racer = Guards::new(memory.clone(), "test/");
        memory.hook(Op::Put, NAME, move || {
            racer.hold(TENANT, OTHER).unwrap();
        });
        assert_eq!(
            guards.hold(TENANT, OPERATION).unwrap_err().code,
            "lifecycle_guard_conflict"
        );
        assert_eq!(guards.current().unwrap().unwrap().operation_id, OTHER);
        // An unknown outcome is retried as the same transition.
        memory.fault(Op::Put, NAME, Fault::After, 0, 1);
        assert_eq!(
            guards.enable_writes(TENANT, OTHER).unwrap_err().code,
            "lifecycle_guard_indeterminate"
        );
        assert_eq!(
            guards.enable_writes(TENANT, OTHER).unwrap().state,
            State::WriteEnabled
        );
    }

    #[test]
    fn a_bound_hold_never_acquires_a_later_version_and_its_fence_proves_it() {
        let memory = Arc::new(Memory::default());
        let guards = guards(&memory);
        let version = |g: &Guards| g.version().unwrap().map(|(_, etag)| etag);
        // Over absence: the fence supersedes it, so a delayed create-only
        // hold conflicts afterwards; idempotent over its own release.
        guards.fence(TENANT, OPERATION, None).unwrap();
        assert_eq!(guards.current().unwrap().unwrap().state, State::Released);
        assert_eq!(
            guards.hold_bound(TENANT, OPERATION, None).unwrap_err().code,
            "operation_terminal"
        );
        guards.fence(TENANT, OPERATION, None).unwrap();
        // A hold bound to a predecessor's released version: a later
        // version (here another operation's released guard) is never
        // acquired, and fencing a superseded binding writes nothing.
        guards.hold(TENANT, OTHER).unwrap();
        guards.release(TENANT, OTHER).unwrap();
        let old = version(&guards).unwrap();
        let fresh = Arc::new(Memory::default());
        let late = Guards::new(fresh.clone(), "test/");
        late.hold(TENANT, OTHER).unwrap();
        late.release(TENANT, OTHER).unwrap();
        let bound = version(&late).unwrap();
        late.hold(TENANT, "11111111111111111111111111111111")
            .unwrap();
        late.release(TENANT, "11111111111111111111111111111111")
            .unwrap();
        let successor = late.current().unwrap();
        assert_eq!(
            late.hold_bound(TENANT, OPERATION, Some(&bound))
                .unwrap_err()
                .code,
            "lifecycle_guard_conflict"
        );
        late.fence(TENANT, OPERATION, Some(&bound)).unwrap();
        assert_eq!(late.current().unwrap(), successor);
        // Over its still-current bound version, the fence supersedes it.
        guards.fence(TENANT, OPERATION, Some(&old)).unwrap();
        assert_eq!(guards.current().unwrap().unwrap().operation_id, OPERATION);
        assert_eq!(
            guards
                .hold_bound(TENANT, OPERATION, Some(&old))
                .unwrap_err()
                .code,
            "operation_terminal"
        );
        // Its own landed hold is released by the fence, idempotently.
        let own = Guards::new(Arc::new(Memory::default()), "test/");
        own.hold_bound(TENANT, OPERATION, None).unwrap();
        assert_eq!(
            own.hold_bound(TENANT, OPERATION, None).unwrap().state,
            State::Held
        );
        own.fence(TENANT, OPERATION, None).unwrap();
        own.fence(TENANT, OPERATION, None).unwrap();
        assert_eq!(own.current().unwrap().unwrap().state, State::Released);
        // Never another operation's guard: fencing over it writes nothing.
        let other = Guards::new(Arc::new(Memory::default()), "test/");
        other.hold(TENANT, OTHER).unwrap();
        other.fence(TENANT, OPERATION, None).unwrap();
        assert_eq!(other.current().unwrap().unwrap().operation_id, OTHER);
        assert_eq!(other.check_transfer(), Err(Refusal::Reserved));
        // An unknown fencing write proves nothing and is retried.
        let unknown = Arc::new(Memory::default());
        let retried = Guards::new(unknown.clone(), "test/");
        unknown.fault(Op::Put, NAME, Fault::Before, 0, 1);
        assert_eq!(
            retried.fence(TENANT, OPERATION, None).unwrap_err().code,
            "lifecycle_guard_indeterminate"
        );
        assert!(retried.current().unwrap().is_none());
        retried.fence(TENANT, OPERATION, None).unwrap();
        assert_eq!(
            unknown.put(NAME, b"{}", Cond::Create),
            Err(StoreError::Conflict)
        );
    }

    #[test]
    fn checks_fail_closed_on_an_unreadable_or_invalid_guard() {
        let memory = Arc::new(Memory::default());
        let guards = guards(&memory);
        guards.hold(TENANT, OPERATION).unwrap();
        guards.release(TENANT, OPERATION).unwrap();
        let good: Value = serde_json::from_slice(&memory.raw(NAME).unwrap()).unwrap();
        let mut cases = Vec::new();
        for (field, value) in [
            ("schema", json!("vlite.lifecycle-guard/2")),
            ("tenant", json!("x")),
            ("operation_id", json!(OPERATION.to_uppercase())),
            ("state", json!("unknown")),
            ("extra", json!(1)),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            cases.push(serde_json::to_vec(&bad).unwrap());
        }
        cases.push(b"{}".to_vec());
        cases.push(vec![b' '; MAX_GUARD_BYTES as usize + 1]);
        for bytes in cases {
            memory.set_raw(NAME, &bytes);
            assert_eq!(guards.check_transfer(), Err(Refusal::Invalid));
            assert_eq!(guards.check_write_enable(), Err(Refusal::Invalid));
            assert_eq!(
                guards.hold(TENANT, OTHER).unwrap_err().code,
                "lifecycle_guard_invalid"
            );
        }
        memory.set_raw(NAME, &serde_json::to_vec(&good).unwrap());
        memory.fault(Op::Get, NAME, Fault::Refuse, 0, 2);
        assert_eq!(guards.check_transfer(), Err(Refusal::Unavailable));
        assert_eq!(guards.check_write_enable(), Err(Refusal::Unavailable));
        assert_eq!(guards.check_transfer(), Ok(()));
    }

    const AUTHORITY: &str = "test/authority.json";

    fn with_authority() -> (Arc<Memory>, AuthorityStore, Observed) {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let observed = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        (memory, store, observed)
    }

    /// The barrier: holding rewrites the authority unchanged, so every
    /// version read before the hold is retired and any transfer or claim
    /// prepared against it loses its CAS.
    #[test]
    fn a_hold_retires_every_authority_version_read_before_it() {
        let (memory, store, observed) = with_authority();
        let bytes = memory.raw(AUTHORITY).unwrap();
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        assert_eq!(memory.raw(AUTHORITY).unwrap(), bytes, "record unchanged");
        assert_ne!(store.read().unwrap().etag, observed.etag);
        assert!(matches!(
            store.claim(&observed, 1),
            Err(AuthorityError::Lost)
        ));
        assert!(matches!(
            store.prepare_transfer(&observed, 1, &observed.record.revision),
            Err(AuthorityError::Lost)
        ));
        // Re-holding (a resumed holder) retires the version again.
        let again = store.read().unwrap();
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        assert_ne!(store.read().unwrap().etag, again.etag);
    }

    /// A hold whose barrier is not proven fails closed: the guard stays
    /// held (no transfer, no claim) and the same hold is retried.
    #[test]
    fn an_unproven_barrier_fails_the_hold_closed_until_retried() {
        type Case = (&'static str, fn(&Memory));
        let cases: [Case; 4] = [
            ("writer_authority_unavailable", |m| {
                m.fault(Op::Get, AUTHORITY, Fault::Refuse, 0, 1)
            }),
            ("writer_authority_unavailable", |m| {
                m.fault(Op::Put, AUTHORITY, Fault::Refuse, 0, 1)
            }),
            // Not applied, and the version is still current.
            ("writer_authority_unresolved", |m| {
                m.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1)
            }),
            // Unknown, and the version cannot be read back.
            ("writer_authority_unresolved", |m| {
                m.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1);
                m.fault(Op::Get, AUTHORITY, Fault::Refuse, 1, 1);
            }),
        ];
        for (code, fault) in cases {
            let (memory, store, observed) = with_authority();
            let guards = guards(&memory);
            fault(&memory);
            assert_eq!(guards.hold(TENANT, OPERATION).unwrap_err().code, code);
            assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
            assert_eq!(guards.check_write_enable(), Err(Refusal::WriteDisabled));
            assert_eq!(store.read().unwrap().etag, observed.etag);
            guards.hold(TENANT, OPERATION).unwrap();
            assert_ne!(store.read().unwrap().etag, observed.etag);
        }
    }

    /// A barrier write that applied with an unknown outcome, or that lost
    /// to another write, still retired the version: the hold is proven.
    #[test]
    fn a_retired_version_proves_the_barrier_whatever_retired_it() {
        let (memory, store, observed) = with_authority();
        memory.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        assert_ne!(store.read().unwrap().etag, observed.etag);

        let (memory, store, observed) = with_authority();
        let rival = store.read().unwrap();
        let racer = AuthorityStore::new(memory.clone(), "test/".into());
        memory.hook(Op::Put, AUTHORITY, move || {
            racer.claim(&rival, 1).unwrap();
        });
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        let current = store.read().unwrap();
        assert_ne!(current.etag, observed.etag);
        assert!(
            current.record.writer_id.is_some(),
            "the holder sees the claim"
        );
    }

    /// The bound hold (the ACA holder's path) has the same barrier, on a
    /// fresh hold and again on its idempotent retry.
    #[test]
    fn a_bound_hold_retires_the_authority_and_again_when_retried() {
        let (memory, store, observed) = with_authority();
        let guards = guards(&memory);
        guards.hold_bound(TENANT, OPERATION, None).unwrap();
        let first = store.read().unwrap();
        assert_ne!(first.etag, observed.etag);
        assert_eq!(first.record, observed.record);
        memory.fault(Op::Put, AUTHORITY, Fault::Refuse, 0, 1);
        assert_eq!(
            guards.hold_bound(TENANT, OPERATION, None).unwrap_err().code,
            "writer_authority_unavailable"
        );
        assert_eq!(guards.check_transfer(), Err(Refusal::Reserved));
        guards.hold_bound(TENANT, OPERATION, None).unwrap();
        assert_ne!(store.read().unwrap().etag, first.etag);
        // Writes enabled: a retried hold leaves an allowed claim alone.
        guards.enable_writes(TENANT, OPERATION).unwrap();
        let enabled = store.read().unwrap();
        guards.hold_bound(TENANT, OPERATION, None).unwrap();
        assert_eq!(store.read().unwrap().etag, enabled.etag);
    }
    /// A hold is established only by a barrier that completed while the
    /// operation still held the guard. Its own cancellation (`release`, or
    /// `fence` for a bound hold) landing during the barrier, possibly
    /// followed by another operation's hold, must not leave the hold
    /// reporting success; a retry reports the same refusal.
    #[test]
    fn a_hold_ended_during_its_barrier_does_not_report_success() {
        for (bound, successor) in [(false, false), (false, true), (true, false), (true, true)] {
            let (memory, _, _) = with_authority();
            let racer = guards(&memory);
            memory.hook(Op::Get, AUTHORITY, move || {
                if bound {
                    racer.fence(TENANT, OPERATION, None).unwrap();
                } else {
                    racer.release(TENANT, OPERATION).unwrap();
                }
                if successor {
                    racer.hold(TENANT, OTHER).unwrap();
                }
            });
            let guards = guards(&memory);
            let hold = || {
                if bound {
                    guards.hold_bound(TENANT, OPERATION, None)
                } else {
                    guards.hold(TENANT, OPERATION)
                }
            };
            let refused = hold().unwrap_err().code;
            let current = guards.current().unwrap().unwrap();
            if successor {
                assert_eq!(refused, "lifecycle_guard_held", "{bound}");
                assert_eq!(
                    (current.operation_id.as_str(), current.state),
                    (OTHER, State::Held)
                );
            } else {
                assert_eq!(refused, "operation_terminal", "{bound}");
                assert_eq!(
                    (current.operation_id.as_str(), current.state),
                    (OPERATION, State::Released)
                );
            }
            assert!(hold().is_err(), "a retry never acquires it either");
        }
    }

    /// A transfer or claim that passed its guard check before the hold and
    /// lands after the guard write but before the barrier read is not
    /// undone. The barrier rewrites the record it finds, so the hold's
    /// established point is after that write: the holder's next authority
    /// read observes it, the writer that landed it must rebase, and every
    /// write prepared on an earlier version still loses.
    #[test]
    fn a_write_landing_between_the_guard_and_its_barrier_is_seen_by_the_holder() {
        let (memory, store, observed) = with_authority();
        let racer = AuthorityStore::new(memory.clone(), "test/".into());
        let stale = observed.clone();
        let landed = Arc::new(std::sync::Mutex::new(None));
        let slot = landed.clone();
        memory.hook(Op::Get, AUTHORITY, move || {
            *slot.lock().unwrap() = Some(racer.claim(&stale, 1).unwrap());
        });
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        let (claim, claimed) = landed.lock().unwrap().take().expect("landed in the window");
        let after = store.read().unwrap();
        assert_eq!(after.record, claimed.record, "the holder sees the claim");
        assert_ne!(
            after.etag, claimed.etag,
            "the claimant's version is retired"
        );
        assert_eq!(store.verify_writer(&claim).unwrap().record, claimed.record);
        assert!(matches!(
            store.prepare_transfer(&observed, 1, &observed.record.revision),
            Err(AuthorityError::Lost)
        ));
        assert!(matches!(
            store.prepare_transfer(&claimed, 1, &claimed.record.revision),
            Err(AuthorityError::Lost)
        ));
        assert_eq!(guards(&memory).check_transfer(), Err(Refusal::Reserved));
    }
    /// No authority yet: nothing can have been read, so nothing to retire.
    #[test]
    fn a_hold_without_an_authority_writes_none() {
        let memory = Arc::new(Memory::default());
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        assert_eq!(memory.raw(AUTHORITY), None);
    }

    const OPS: &str = "ops";

    /// DD-009 S5 G2/T3: the holder's own transfer. The legacy check keeps
    /// refusing every caller while the guard is held, the holder included.
    /// The owner-scoped grant admits exactly the holding operation, under
    /// the exact target, at the fence its journal holds now: a retained
    /// A/1 is refused once B/2 or A/3 owns, as are another operation,
    /// tenant, target or attempt. Checking writes nothing, so the guard is
    /// never released to transfer, and a write-enabled or released guard
    /// grants nothing.
    #[test]
    fn only_the_holder_at_its_current_fence_may_transfer_while_it_holds() {
        let (memory, _, _) = with_authority();
        let guards = guards(&memory);
        let ops = Operations::new(memory.clone(), OPS);
        let a1 = ops.claim(OPERATION, "worker-a", None).unwrap();
        let check = |target: &str, tenant: &str, operation_id: &str, fence: &Fence| {
            guards
                .check_owner_transfer(
                    &ops,
                    &OwnerTransfer {
                        target,
                        tenant,
                        operation_id,
                        fence,
                    },
                )
                .map_err(|error| error.code)
        };
        let fence = |attempt: &str, epoch| Fence {
            attempt: attempt.into(),
            epoch,
        };
        let mut wrong = Vec::new();
        let mut expect = |case: &str, got: Result<(), &str>, want: Result<(), &str>| {
            if got != want {
                wrong.push(format!("{case}: got {got:?}, want {want:?}"));
            }
        };
        expect(
            "no guard",
            check("test/", TENANT, OPERATION, &a1),
            Err("lifecycle_guard_not_held"),
        );
        guards.hold(TENANT, OPERATION).unwrap();
        let held = (memory.raw(NAME).unwrap(), guards.version().unwrap());
        expect(
            "legacy check, holder included",
            guards.check_transfer().map_err(Refusal::code),
            Err("lifecycle_reserved"),
        );
        expect("holder", check("test/", TENANT, OPERATION, &a1), Ok(()));
        // Another operation with a fence its own journal holds: only the
        // guard's operation binding refuses it.
        let foreign = ops.claim(OTHER, "worker-b", None).unwrap();
        expect(
            "another operation",
            check("test/", TENANT, OTHER, &foreign),
            Err("lifecycle_guard_held"),
        );
        expect(
            "another tenant",
            check("test/", OTHER, OPERATION, &a1),
            Err("lifecycle_guard_held"),
        );
        expect(
            "another target",
            check("other/", TENANT, OPERATION, &a1),
            Err("lifecycle_transfer_target_mismatch"),
        );
        expect(
            "another attempt",
            check("test/", TENANT, OPERATION, &fence("worker-b", 1)),
            Err("actuator_not_owner"),
        );
        expect(
            "an unclaimed generation",
            check("test/", TENANT, OPERATION, &fence("worker-a", 2)),
            Err("actuator_fence_stale"),
        );
        let b2 = ops
            .claim(
                OPERATION,
                "worker-b",
                Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
            )
            .unwrap();
        expect(
            "A/1 after B/2",
            check("test/", TENANT, OPERATION, &a1),
            Err("actuator_fence_stale"),
        );
        expect("B/2", check("test/", TENANT, OPERATION, &b2), Ok(()));
        let a3 = ops
            .claim(
                OPERATION,
                "worker-a",
                Some(&ActuatorStopped::proven_for_test("worker-b", 2)),
            )
            .unwrap();
        expect(
            "retained A/1 after A/3",
            check("test/", TENANT, OPERATION, &a1),
            Err("actuator_fence_stale"),
        );
        expect(
            "B/2 after A/3",
            check("test/", TENANT, OPERATION, &b2),
            Err("actuator_fence_stale"),
        );
        expect("A/3", check("test/", TENANT, OPERATION, &a3), Ok(()));
        // Checking never released, re-held or rewrote the guard.
        let unchanged = (memory.raw(NAME).unwrap(), guards.version().unwrap()) == held;
        expect(
            "guard unchanged by the checks",
            if unchanged { Ok(()) } else { Err("changed") },
            Ok(()),
        );
        guards.enable_writes(TENANT, OPERATION).unwrap();
        expect(
            "write enabled",
            check("test/", TENANT, OPERATION, &a3),
            Err("lifecycle_transfer_write_enabled"),
        );
        guards.release(TENANT, OPERATION).unwrap();
        expect(
            "released",
            check("test/", TENANT, OPERATION, &a3),
            Err("operation_terminal"),
        );
        assert!(wrong.is_empty(), "owner transfer grant: {wrong:#?}");
    }

    /// The grant proves the guard was held throughout its fence check: if
    /// the holder's guard is released (and possibly held by another
    /// operation) while the journal is read, it grants nothing.
    #[test]
    fn an_owner_transfer_is_refused_if_the_guard_moves_during_its_fence_check() {
        for successor in [false, true] {
            let (memory, _, _) = with_authority();
            let ops = Operations::new(memory.clone(), OPS);
            let fence = ops.claim(OPERATION, "worker-a", None).unwrap();
            guards(&memory).hold(TENANT, OPERATION).unwrap();
            let racer = guards(&memory);
            memory.hook(Op::Get, "ops/operations/", move || {
                racer.release(TENANT, OPERATION).unwrap();
                if successor {
                    racer.hold(TENANT, OTHER).unwrap();
                }
            });
            let refused = guards(&memory)
                .check_owner_transfer(
                    &ops,
                    &OwnerTransfer {
                        target: "test/",
                        tenant: TENANT,
                        operation_id: OPERATION,
                        fence: &fence,
                    },
                )
                .unwrap_err();
            assert_eq!(refused.code, "lifecycle_guard_conflict", "{successor}");
        }
    }

    /// The second guard read compares the version, not only the content:
    /// a rewrite of the same bytes under a new version while the journal
    /// is read refuses. `move_to` never makes such a write (it is
    /// idempotent and forward-only); this models any other store writer.
    #[test]
    fn an_owner_transfer_refuses_a_same_content_guard_rewrite() {
        let (memory, _, _) = with_authority();
        let ops = Operations::new(memory.clone(), OPS);
        let fence = ops.claim(OPERATION, "worker-a", None).unwrap();
        guards(&memory).hold(TENANT, OPERATION).unwrap();
        let before = guards(&memory).version().unwrap().unwrap();
        let bytes = memory.raw(NAME).unwrap();
        let racer = memory.clone();
        memory.hook(Op::Get, "ops/operations/", move || {
            racer.set_raw(NAME, &bytes);
        });
        let result = guards(&memory).check_owner_transfer(
            &ops,
            &OwnerTransfer {
                target: "test/",
                tenant: TENANT,
                operation_id: OPERATION,
                fence: &fence,
            },
        );
        let after = guards(&memory).version().unwrap().unwrap();
        assert_eq!(after.0, before.0);
        assert_ne!(after.1, before.1);
        assert_eq!(
            result.map_err(|error| error.code),
            Err("lifecycle_guard_conflict")
        );
    }

    /// DD-009 decision 23(a): after its T the holder keeps custody of its
    /// guard through `check_owner_after_transfer`. It is the transfer grant
    /// (the exact target, the holding tenant and operation, and the fence
    /// that operation's journal holds now), except that it also admits the
    /// holder's write-enabled guard, which the handoff makes. The transfer
    /// grant still refuses that guard, so the holder never transfers once
    /// writes are enabled, and the legacy check still refuses every
    /// transfer while a writer may claim. Another operation's guard, held
    /// or write-enabled, a released guard and a stale fence grant nothing,
    /// and checking writes nothing.
    #[test]
    fn dd009_only_the_holder_at_its_current_fence_keeps_custody_after_its_transfer() {
        let (memory, _, _) = with_authority();
        let guards = guards(&memory);
        let ops = Operations::new(memory.clone(), OPS);
        let a1 = ops.claim(OPERATION, "worker-a", None).unwrap();
        let custody = |target: &str, tenant: &str, operation_id: &str, fence: &Fence| {
            guards
                .check_owner_after_transfer(
                    &ops,
                    &OwnerTransfer {
                        target,
                        tenant,
                        operation_id,
                        fence,
                    },
                )
                .map_err(|error| error.code)
        };
        let fence = |attempt: &str, epoch| Fence {
            attempt: attempt.into(),
            epoch,
        };
        let mut wrong = Vec::new();
        let mut expect = |case: &str, got: Result<(), &str>, want: Result<(), &str>| {
            if got != want {
                wrong.push(format!("{case}: got {got:?}, want {want:?}"));
            }
        };
        expect(
            "no guard",
            custody("test/", TENANT, OPERATION, &a1),
            Err("lifecycle_guard_not_held"),
        );
        guards.hold(TENANT, OPERATION).unwrap();
        expect("held", custody("test/", TENANT, OPERATION, &a1), Ok(()));
        guards.enable_writes(TENANT, OPERATION).unwrap();
        let enabled = (memory.raw(NAME).unwrap(), guards.version().unwrap());
        expect(
            "write enabled",
            custody("test/", TENANT, OPERATION, &a1),
            Ok(()),
        );
        expect(
            "the transfer grant, write enabled",
            guards
                .check_owner_transfer(
                    &ops,
                    &OwnerTransfer {
                        target: "test/",
                        tenant: TENANT,
                        operation_id: OPERATION,
                        fence: &a1,
                    },
                )
                .map_err(|error| error.code),
            Err("lifecycle_transfer_write_enabled"),
        );
        expect(
            "the legacy transfer check, write enabled",
            guards.check_transfer().map_err(Refusal::code),
            Err("lifecycle_reserved"),
        );
        expect(
            "a writer claim, write enabled",
            guards.check_write_enable().map_err(Refusal::code),
            Ok(()),
        );
        let foreign = ops.claim(OTHER, "worker-b", None).unwrap();
        expect(
            "another operation",
            custody("test/", TENANT, OTHER, &foreign),
            Err("lifecycle_guard_held"),
        );
        expect(
            "another tenant",
            custody("test/", OTHER, OPERATION, &a1),
            Err("lifecycle_guard_held"),
        );
        expect(
            "another target",
            custody("other/", TENANT, OPERATION, &a1),
            Err("lifecycle_transfer_target_mismatch"),
        );
        expect(
            "another attempt",
            custody("test/", TENANT, OPERATION, &fence("worker-b", 1)),
            Err("actuator_not_owner"),
        );
        expect(
            "an unclaimed generation",
            custody("test/", TENANT, OPERATION, &fence("worker-a", 2)),
            Err("actuator_fence_stale"),
        );
        let b2 = ops
            .claim(
                OPERATION,
                "worker-b",
                Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
            )
            .unwrap();
        expect(
            "A/1 after B/2",
            custody("test/", TENANT, OPERATION, &a1),
            Err("actuator_fence_stale"),
        );
        expect("B/2", custody("test/", TENANT, OPERATION, &b2), Ok(()));
        let unchanged = (memory.raw(NAME).unwrap(), guards.version().unwrap()) == enabled;
        expect(
            "guard unchanged by the checks",
            if unchanged { Ok(()) } else { Err("changed") },
            Ok(()),
        );
        guards.release(TENANT, OPERATION).unwrap();
        expect(
            "released",
            custody("test/", TENANT, OPERATION, &b2),
            Err("operation_terminal"),
        );
        guards.hold(TENANT, OTHER).unwrap();
        guards.enable_writes(TENANT, OTHER).unwrap();
        expect(
            "another operation's write-enabled guard",
            custody("test/", TENANT, OPERATION, &b2),
            Err("lifecycle_guard_held"),
        );
        assert!(wrong.is_empty(), "custody grant: {wrong:#?}");
    }

    /// DD-009 decision 23(a): like the transfer grant, custody proves the
    /// guard did not move across its fence check, held or write-enabled.
    /// If the holder's guard is released (and possibly held by another
    /// operation) or rewritten with the same bytes under a new version
    /// while the journal is read, it grants nothing.
    #[test]
    fn dd009_custody_is_refused_if_the_guard_moves_during_its_fence_check() {
        for write_enabled in [false, true] {
            for race in ["release", "successor", "rewrite"] {
                let (memory, _, _) = with_authority();
                let ops = Operations::new(memory.clone(), OPS);
                let fence = ops.claim(OPERATION, "worker-a", None).unwrap();
                guards(&memory).hold(TENANT, OPERATION).unwrap();
                if write_enabled {
                    guards(&memory).enable_writes(TENANT, OPERATION).unwrap();
                }
                let racer = guards(&memory);
                let raw = memory.clone();
                let bytes = memory.raw(NAME).unwrap();
                memory.hook(Op::Get, "ops/operations/", move || match race {
                    "release" => {
                        racer.release(TENANT, OPERATION).unwrap();
                    }
                    "successor" => {
                        racer.release(TENANT, OPERATION).unwrap();
                        racer.hold(TENANT, OTHER).unwrap();
                    }
                    _ => raw.set_raw(NAME, &bytes),
                });
                let refused = guards(&memory)
                    .check_owner_after_transfer(
                        &ops,
                        &OwnerTransfer {
                            target: "test/",
                            tenant: TENANT,
                            operation_id: OPERATION,
                            fence: &fence,
                        },
                    )
                    .unwrap_err();
                assert_eq!(
                    refused.code, "lifecycle_guard_conflict",
                    "{write_enabled} {race}"
                );
            }
        }
    }
}

/// DD-009 E7 item 9, ruling 1: the R1 hook's killing test at `move_to`.
#[cfg(test)]
#[path = "guard_r1_hook_tests.rs"]
mod guard_r1_hook;
