//! Fence-aware handoff; generic lifecycle transitions retain their semantics.
#![allow(dead_code)]

use super::*;
use crate::server::control_state::ResourceOwner;

impl Guards {
    pub(in crate::server) fn take_over_suffix(
        &self,
        tenant: &str,
        owner: &ResourceOwner,
        check_owner: impl Fn() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let (mut current, version) = self.held_by(tenant, &owner.operation_id, true)?;
        if !owner.follows(current.suffix_owner.as_ref()) {
            return Err(stale());
        }
        if current.suffix_owner.as_ref() != Some(owner) {
            current.suffix_owner = Some(owner.clone());
            check_owner()?;
            self.write_settled(&current, &version)?;
        } else {
            check_owner()?;
        }
        self.exact_suffix(&current)?;
        check_owner()
    }

    pub(in crate::server) fn handoff_suffix(
        &self,
        tenant: &str,
        owner: &ResourceOwner,
        check_owner: impl Fn() -> Result<(), ApiError>,
    ) -> Result<(Guard, String), ApiError> {
        let (mut current, version) = self.held_by(tenant, &owner.operation_id, true)?;
        if current.suffix_owner.as_ref() != Some(owner) {
            return Err(stale());
        }
        if current.state == State::WriteEnabled {
            check_owner()?;
            return self.exact_suffix(&current);
        }
        current.state = State::WriteEnabled;
        // Keep this version from before the final journal-owner check.
        check_owner()?;
        self.write_settled(&current, &version)?;
        let read = self.exact_suffix(&current)?;
        check_owner()?;
        Ok(read)
    }

    fn exact_suffix(&self, expected: &Guard) -> Result<(Guard, String), ApiError> {
        match self.read().map_err(Refusal::error)? {
            Some((current, version)) if current == *expected && !version.is_empty() => {
                Ok((current, version))
            }
            _ => Err(stale()),
        }
    }

    fn write_settled(&self, next: &Guard, version: &str) -> Result<(), ApiError> {
        match self.write(next, Cond::Match(version)) {
            Ok(_) => {}
            Err(error) if error.code == "lifecycle_guard_indeterminate" => {}
            Err(error) => return Err(error),
        }
        self.exact_suffix(next).map(drop)
    }
}

fn stale() -> ApiError {
    conflict(
        "suffix_resource_changed",
        "the suffix guard or owner changed",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};

    fn owner(fence: u64) -> ResourceOwner {
        ResourceOwner {
            operation_id: "1".repeat(32),
            lifecycle_generation: 1,
            attempt: format!("attempt-{fence}"),
            fence,
        }
    }

    fn setup() -> (Arc<Memory>, Guards, String) {
        let memory = Arc::new(Memory::default());
        let guards = Guards::new(memory.clone(), "target/");
        let tenant = "0".repeat(32);
        guards.hold(&tenant, &owner(1).operation_id).unwrap();
        guards
            .take_over_suffix(&tenant, &owner(1), || Ok(()))
            .unwrap();
        (memory, guards, tenant)
    }

    #[test]
    fn guard_adopts_write_enabled_without_another_write() {
        let (memory, guards, tenant) = setup();
        let first = guards
            .handoff_suffix(&tenant, &owner(1), || Ok(()))
            .unwrap();
        memory.fault(Op::Put, OBJECT, Fault::Refuse, 0, 1);
        let second = guards
            .handoff_suffix(&tenant, &owner(1), || Ok(()))
            .unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn guard_lost_applied_and_unapplied_responses_are_read_first() {
        for fault in [Fault::Before, Fault::After] {
            let (memory, guards, tenant) = setup();
            memory.fault(Op::Put, OBJECT, fault, 0, 1);
            let result = guards.handoff_suffix(&tenant, &owner(1), || Ok(()));
            assert_eq!(result.is_ok(), fault == Fault::After);
            let result = guards
                .handoff_suffix(&tenant, &owner(1), || Ok(()))
                .unwrap();
            assert_eq!(result.0.state, State::WriteEnabled);
        }
    }

    #[test]
    fn guard_takeover_settles_lost_response_before_handoff() {
        for fault in [Fault::Before, Fault::After] {
            let (memory, guards, tenant) = setup();
            memory.fault(Op::Put, OBJECT, fault, 0, 1);
            assert_eq!(
                guards
                    .take_over_suffix(&tenant, &owner(2), || Ok(()))
                    .is_ok(),
                fault == Fault::After
            );
            if fault == Fault::Before {
                assert!(
                    guards
                        .handoff_suffix(&tenant, &owner(2), || Ok(()))
                        .is_err()
                );
            }
            guards
                .take_over_suffix(&tenant, &owner(2), || Ok(()))
                .unwrap();
            guards
                .handoff_suffix(&tenant, &owner(2), || Ok(()))
                .unwrap();
            assert!(
                guards
                    .handoff_suffix(&tenant, &owner(1), || Ok(()))
                    .is_err()
            );
        }
    }

    #[test]
    fn guard_takeover_after_final_check_rejects_old_cas() {
        let (memory, guards, tenant) = setup();
        let old = owner(1);
        // The journal check has succeeded; B retires the captured resource version.
        let result = guards.handoff_suffix(&tenant, &old, || {
            Guards::new(memory.clone(), "target/").take_over_suffix(&tenant, &owner(2), || Ok(()))
        });
        assert!(
            result.is_err(),
            "an old guard CAS must not commit after takeover"
        );
        let (current, _) = guards.read().unwrap().unwrap();
        assert_eq!(current.state, State::Held);
        assert_eq!(current.suffix_owner, Some(owner(2)));
    }

    #[test]
    fn guard_takeover_at_store_commit_rejects_old_cas_without_retry() {
        let (memory, guards, tenant) = setup();
        let backend = memory.clone();
        let tenant_b = tenant.clone();
        memory.hook(Op::Put, OBJECT, move || {
            Guards::new(backend, "target/")
                .take_over_suffix(&tenant_b, &owner(2), || Ok(()))
                .unwrap();
        });
        assert!(
            guards
                .handoff_suffix(&tenant, &owner(1), || Ok(()))
                .is_err()
        );
        let (current, _) = guards.read().unwrap().unwrap();
        assert_eq!(current.state, State::Held, "no stale effect may land");
        assert_eq!(current.suffix_owner, Some(owner(2)));
    }

    #[test]
    fn guard_requires_exact_handoff_readback() {
        let (memory, guards, tenant) = setup();
        memory.fault(Op::Get, OBJECT, Fault::Before, 1, 1);
        assert!(
            guards
                .handoff_suffix(&tenant, &owner(1), || Ok(()))
                .is_err()
        );
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            State::WriteEnabled
        );
        guards
            .handoff_suffix(&tenant, &owner(1), || Ok(()))
            .unwrap();
    }

    /// Owner review R-F1: once a suffix owner is installed, the generic,
    /// unfenced transitions (decision 23(a)'s `hand_over`,
    /// `establish_authority`'s `hold` and `enable_writes`) neither clear the
    /// fence nor acknowledge a handoff they did not make; only the fenced
    /// `handoff_suffix` enables writes. The terminal `release` still ends
    /// the operation, after which no suffix step is admitted.
    #[test]
    fn generic_transitions_never_bypass_the_suffix_fence() {
        let (_, guards, tenant) = setup();
        let operation = owner(1).operation_id;
        for handed_over in [false, true] {
            if handed_over {
                guards
                    .handoff_suffix(&tenant, &owner(1), || Ok(()))
                    .unwrap();
            }
            let before = guards.current().unwrap().unwrap();
            assert_eq!(before.suffix_owner, Some(owner(1)));
            for (what, result) in [
                ("enable_writes", guards.enable_writes(&tenant, &operation)),
                ("hold", guards.hold(&tenant, &operation)),
            ] {
                assert_eq!(
                    result.unwrap_err().code,
                    "lifecycle_guard_suffix_owned",
                    "{what}, handed over: {handed_over}"
                );
                assert_eq!(guards.current().unwrap().unwrap(), before, "{what}");
            }
        }
        guards.release(&tenant, &operation).unwrap();
        assert_eq!(guards.current().unwrap().unwrap().state, State::Released);
        assert!(
            guards
                .take_over_suffix(&tenant, &owner(2), || Ok(()))
                .is_err()
        );
        assert!(
            guards
                .handoff_suffix(&tenant, &owner(1), || Ok(()))
                .is_err()
        );
    }

    #[test]
    fn guard_rejects_wrong_owner_and_legacy_bytes_are_identical() {
        let legacy = format!(
            r#"{{"schema":"{SCHEMA}","tenant":"{}","operation_id":"{}","state":"held"}}"#,
            "0".repeat(32),
            "1".repeat(32)
        );
        let parsed: Guard = serde_json::from_str(&legacy).unwrap();
        assert_eq!(serde_json::to_string(&parsed).unwrap(), legacy);
        let (_, guards, tenant) = setup();
        let mut wrong = owner(1);
        wrong.lifecycle_generation += 1;
        assert!(guards.handoff_suffix(&tenant, &wrong, || Ok(())).is_err());
    }

    #[test]
    #[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
    fn guard_azurite_paused_after_final_owner_check() {
        let lab = crate::server::tenant_provisioning::landed_fixture::Landed::new();
        let a = lab.claim("guard-real-a").unwrap();
        let owner_a = ResourceOwner::of(&a);
        let (store, prefix) = control_state::Objects::suffix_azurite_for_test();
        let guards = Guards::new(store, &prefix);
        let tenant = &lab.intent().tenant_id;
        guards.hold(tenant, a.operation_id()).unwrap();
        guards
            .take_over_suffix(tenant, &owner_a, || lab.operations().suffix_holds(&a))
            .unwrap();
        let result = guards.handoff_suffix(tenant, &owner_a, || {
            lab.operations().suffix_holds(&a)?;
            // A is now paused after its final ownership check, before the real Azure PUT.
            let b = lab.claim("guard-real-b")?;
            guards.take_over_suffix(tenant, &ResourceOwner::of(&b), || {
                lab.operations().suffix_holds(&b)
            })
        });
        assert!(result.is_err(), "Azurite must reject A's retired If-Match");
        assert_eq!(guards.current().unwrap().unwrap().state, State::Held);
    }
}
