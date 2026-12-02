//! DD-009 CR-S5-L1: what a lifecycle operation's reservation binds.
//!
//! The control-state slot records the holder, its request digest and
//! generation, and whether cancellation was requested. It does not record
//! the exact target or the guard version the operation acquires the target
//! over. [`Binding`] records both, once, right after the reservation, under
//! the operation's records (`{prefix}/operations/{operation_id}/binding.json`).
//! It is create-only: the first writer wins, and nothing rewrites or
//! deletes it, so it stays after the operation ends as the record of what
//! that reservation bound. The production lifecycle slot port
//! (`ControlSlots`, in the failover lifecycle coordinator) reads the slot
//! and this record together, and only for the slot's current holder.
use super::*;
use crate::server::failover::api::TargetBinding;
use guard::State;

pub(in crate::server) const BINDING_SCHEMA: &str = "vlite.lifecycle-target-binding/1";
const FILE: &str = "binding.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Binding {
    pub(in crate::server) schema: String,
    pub(in crate::server) tenant: String,
    pub(in crate::server) operation_id: String,
    /// The reservation's request digest, as the slot records it.
    pub(in crate::server) request_digest: String,
    /// The slot's generation; equal to `target.lifecycle_generation`.
    pub(in crate::server) lifecycle_generation: u64,
    pub(in crate::server) target: TargetBinding,
    /// The guard version the reservation acquired the target over (`None`:
    /// no guard object yet). Step 1 holds the guard over exactly this
    /// version (`Guards::hold_bound`), so a guard anyone takes later fails
    /// that hold.
    pub(in crate::server) guard_bound: Option<String>,
}

impl Binding {
    fn valid(&self) -> bool {
        self.schema == BINDING_SCHEMA
            && is_hex(&self.tenant, 32)
            && is_hex(&self.operation_id, 32)
            && is_hex(&self.request_digest, 64)
            && self.lifecycle_generation != 0
            && self.target.lifecycle_generation == self.lifecycle_generation.into()
            && self
                .guard_bound
                .as_deref()
                .is_none_or(|etag| !etag.is_empty())
    }

    /// The same reservation and target; the guard version is the first
    /// writer's observation, so a retry does not compare it.
    fn same_reservation(&self, other: &Self) -> bool {
        Self {
            guard_bound: None,
            ..self.clone()
        } == Self {
            guard_bound: None,
            ..other.clone()
        }
    }
}

fn target_mismatch() -> ApiError {
    conflict(
        "lifecycle_target_mismatch",
        "the operation's reservation binds another target or lifecycle generation",
    )
}

impl Operations {
    /// DD-009 CR-S5-L1: records, create-only, the exact `target` and the
    /// guard version that `operation_id`'s reservation of `tenant` binds.
    /// The operation must hold the tenant's slot, uncancelled, at the
    /// target's lifecycle generation; and no operation may hold the
    /// target's guard (`guards`), whose current version is bound. A retry
    /// returns the recorded binding; a binding of another target or
    /// generation is refused (`lifecycle_target_mismatch`). Nothing is
    /// written when any check fails. The decision-23 transfer verb is its
    /// first production caller.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn bind_target(
        &self,
        objects: &Objects,
        guards: &Guards,
        tenant: &str,
        operation_id: &str,
        target: &TargetBinding,
    ) -> Result<Binding, ApiError> {
        let (snapshot, _) = objects.read()?;
        let Some(control_state::Lifecycle {
            generation,
            slot:
                Slot::Reserved {
                    operation_id: holder,
                    request_digest,
                    cancellation_requested,
                    ..
                },
            ..
        }) = snapshot.lifecycle(tenant)
        else {
            return Err(not_reserved());
        };
        if holder != operation_id {
            return Err(not_reserved());
        }
        if *cancellation_requested {
            return Err(conflict(
                "lifecycle_cancellation_requested",
                "cancellation was requested; the operation binds no target",
            ));
        }
        if target.lifecycle_generation != (*generation).into() {
            return Err(target_mismatch());
        }
        let wanted = Binding {
            schema: BINDING_SCHEMA.to_owned(),
            tenant: tenant.to_owned(),
            operation_id: operation_id.to_owned(),
            request_digest: request_digest.clone(),
            lifecycle_generation: *generation,
            target: target.clone(),
            guard_bound: None,
        };
        if !wanted.valid() {
            return Err(invalid("the lifecycle target binding is invalid"));
        }
        if let Some(recorded) = self.binding(operation_id)? {
            return recorded_or_mismatch(recorded, &wanted);
        }
        let guard_bound = match guards.version()? {
            None => None,
            Some((guard, version)) if guard.state == State::Released => Some(version),
            Some(_) => {
                return Err(conflict(
                    "lifecycle_guard_held",
                    "an operation holds this target's lifecycle guard",
                ));
            }
        };
        let binding = Binding {
            guard_bound,
            ..wanted
        };
        let bytes = serde_json::to_vec(&binding).map_err(|_| state_invalid())?;
        if self.create(&self.name(operation_id, FILE), &bytes)? {
            return Ok(binding);
        }
        match self.binding(operation_id)? {
            Some(recorded) => recorded_or_mismatch(recorded, &binding),
            None => Err(indeterminate()),
        }
    }

    /// The operation's binding record, or `None` when it has none.
    pub(in crate::server) fn binding(
        &self,
        operation_id: &str,
    ) -> Result<Option<Binding>, ApiError> {
        let Some((bytes, _)) = self.get(&self.name(operation_id, FILE))? else {
            return Ok(None);
        };
        let binding: Binding = Self::parse(&bytes)?;
        if !binding.valid() || binding.operation_id != operation_id {
            return Err(state_invalid());
        }
        Ok(Some(binding))
    }
}

fn not_reserved() -> ApiError {
    conflict(
        "lifecycle_not_reserved",
        "the operation does not hold the tenant's lifecycle slot",
    )
}

fn recorded_or_mismatch(recorded: Binding, wanted: &Binding) -> Result<Binding, ApiError> {
    if recorded.same_reservation(wanted) {
        Ok(recorded)
    } else {
        Err(target_mismatch())
    }
}
