//! E5 replay over the resource-fenced K3 ledger; no production enablement.
#![allow(dead_code)]

use super::{
    contract,
    driver::{ClosureReplayPort, PortError},
};
use crate::server::{
    ApiError, cloud_backup as cloud,
    reader_apply::{closure, enrollment::VerifiedEnrollment},
    tenant_provisioning::{
        no_readers_seam::NoReadersAuthorizer, trusted_invocation::AbsentPlanInputs,
    },
};
use std::sync::{Arc, Mutex};

fn unavailable() -> PortError {
    PortError::Refused(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        "DD-009 E7: no verified K3 backend was supplied",
    ))
}

fn pending(error: closure::ClosureError) -> PortError {
    let (category, subject) = match error {
        closure::ClosureError::Invalid(subject) => ("Invalid", subject),
        closure::ClosureError::Changed(subject) => ("Changed", subject),
        closure::ClosureError::Unavailable(subject) => ("Unreadable", subject),
    };
    PortError::Pending(contract::PendingReason {
        category: category.into(),
        subject: format!("K3: {subject}"),
    })
}

pub(super) struct ClosureAdapter {
    connected: Option<Connected>,
}

struct Connected {
    sets: cloud::Sets,
    verified: VerifiedEnrollment,
    binding: closure::Binding,
    startup: Mutex<Option<contract::StartupBinding>>,
    absent: Option<Arc<dyn AbsentPlanInputs>>,
    no_readers: Option<Arc<dyn NoReadersAuthorizer>>,
}

impl ClosureAdapter {
    pub(super) fn unwired() -> Self {
        Self { connected: None }
    }

    pub(super) fn verified(
        sets: cloud::Sets,
        verified: VerifiedEnrollment,
        binding: &closure::Binding,
    ) -> Result<Self, PortError> {
        closure::production::Backend::verified(&sets, &verified, binding).map_err(pending)?;
        Ok(Self {
            connected: Some(Connected {
                sets,
                verified,
                binding: binding.clone(),
                startup: Mutex::new(None),
                absent: None,
                no_readers: None,
            }),
        })
    }

    pub(super) fn with_absent(mut self, inputs: Arc<dyn AbsentPlanInputs>) -> Self {
        if let Some(connected) = &mut self.connected {
            connected.absent = Some(inputs);
        }
        self
    }

    pub(super) fn with_no_readers(mut self, authorizer: Arc<dyn NoReadersAuthorizer>) -> Self {
        if let Some(connected) = &mut self.connected {
            connected.no_readers = Some(authorizer);
        }
        self
    }

    fn connected(&self) -> Result<&Connected, PortError> {
        let connected = self.connected.as_ref().ok_or_else(unavailable)?;
        connected
            .verified
            .reverify(&connected.sets)
            .map_err(|_| pending(closure::ClosureError::Changed("verified enrollment")))?;
        Ok(connected)
    }

    fn installed(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<(&Connected, closure::production::Backend<'_>), PortError> {
        let connected = self.connected()?;
        if binding != &connected.binding {
            return Err(pending(closure::ClosureError::Changed("replay binding")));
        }
        let backend = connected.backend(owner)?;
        Ok((connected, backend))
    }

    fn current(
        &self,
        owner: &closure::Owner,
    ) -> Result<(&Connected, closure::production::Backend<'_>), PortError> {
        let connected = self.connected()?;
        Ok((connected, connected.backend(owner)?))
    }
}

impl Connected {
    fn configured(&self) -> Result<closure::production::Backend<'_>, PortError> {
        let mut backend =
            closure::production::Backend::verified(&self.sets, &self.verified, &self.binding)
                .map_err(pending)?;
        if let Some(inputs) = &self.absent {
            backend = backend.with_absent(inputs.clone());
        }
        if let Some(authorizer) = &self.no_readers {
            backend = backend.with_no_readers(authorizer.clone());
        }
        if let Some(startup) = self
            .startup
            .lock()
            .map_err(|_| pending(closure::ClosureError::Unavailable("adapter startup")))?
            .as_ref()
        {
            backend = backend.with_startup(startup.clone());
        }
        Ok(backend)
    }

    fn backend(
        &self,
        owner: &closure::Owner,
    ) -> Result<closure::production::Backend<'_>, PortError> {
        let backend = self.configured()?;
        backend.take_over(owner).map_err(pending)?;
        Ok(backend)
    }
}

impl ClosureReplayPort for ClosureAdapter {
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        startup: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        use closure::ClosurePort;
        let connected = self.connected()?;
        let binding = &connected.binding;
        let authentic = connected.verified.binding();
        let first = startup
            .first_head
            .as_ref()
            .ok_or_else(|| pending(closure::ClosureError::Changed("first head binding")))?;
        if identity.operation_id != binding.operation
            || identity.lifecycle_generation != binding.lifecycle_generation
            || identity.authority_prefix != connected.verified.target().authority_prefix
            || startup.epoch != binding.epoch
            || startup.writer != binding.writer
            || startup.nonce != binding.nonce
            || startup.claim.locator != authentic.claim.name
            || startup.claim.digest != authentic.claim.sha256
            || startup.claim.revision != authentic.claim.etag
            || first.locator != authentic.first_head.name
            || first.digest != authentic.first_head.sha256
            || first.revision != authentic.first_head.etag
        {
            return Err(pending(closure::ClosureError::Changed(
                "suffix startup binding",
            )));
        }
        {
            let mut observed = connected
                .startup
                .lock()
                .map_err(|_| pending(closure::ClosureError::Unavailable("adapter startup")))?;
            if observed.as_ref().is_some_and(|prior| prior != startup) {
                return Err(pending(closure::ClosureError::Changed(
                    "suffix startup changed",
                )));
            }
            *observed = Some(startup.clone());
        }
        let backend = connected.configured()?;
        if backend.plan().map_err(pending)?.binding != *binding {
            return Err(pending(closure::ClosureError::Changed("live K3 binding")));
        }
        Ok(binding.clone())
    }

    fn resume(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        let (c, backend) = self.installed(binding, owner)?;
        closure::resume(&backend, &backend, &c.sets, &c.verified, binding, owner).map_err(pending)
    }

    fn begin(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        let (c, backend) = self.installed(binding, owner)?;
        closure::begin(&backend, &backend, &c.sets, &c.verified, binding, owner).map_err(pending)
    }

    fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        let (c, backend) = self.current(held.owner())?;
        let backend = backend.superseding();
        held.supersede(&backend, &backend, &c.sets, &c.verified)
            .map_err(pending)
    }

    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        let (c, backend) = self.current(held.owner())?;
        held.finish(&backend, &backend, &c.sets, &c.verified)
            .map_err(pending)
    }

    fn reresolve(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        let (c, backend) = self.installed(binding, owner)?;
        closure::reresolve(
            &backend,
            &backend,
            &c.sets,
            &c.verified,
            binding,
            owner,
            digest,
        )
        .map_err(pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cloud::ObjectStore;

    #[test]
    fn missing_qualification_refuses_without_effects() {
        let binding = closure::Binding {
            operation: "operation".into(),
            lifecycle_generation: 1,
            epoch: 2,
            writer: "writer".into(),
            nonce: "b".repeat(32),
            binding_generation: 1,
            authority: closure::Authority::ReaderEnrollment(closure::ObjectRef {
                name: "ops/enrollment.json".into(),
                sha256: "0".repeat(64),
                etag: "etag".into(),
            }),
        };
        let owner = closure::Owner {
            owner_digest: "a".repeat(64),
            fence: 1,
        };
        let adapter = ClosureAdapter::unwired();
        for result in [
            adapter.resume(&binding, &owner).map(|_| ()),
            adapter.begin(&binding, &owner).map(|_| ()),
            adapter
                .reresolve(&binding, &owner, &"0".repeat(64))
                .map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(PortError::Refused(error)) if error.code == "qualification_missing")
            );
        }
    }

    #[test]
    fn k3_unknowns_remain_explicit_pending_reasons() {
        for (error, category) in [
            (closure::ClosureError::Invalid("root"), "Invalid"),
            (closure::ClosureError::Changed("route"), "Changed"),
            (closure::ClosureError::Unavailable("C4"), "Unreadable"),
        ] {
            assert!(
                matches!(pending(error), PortError::Pending(reason) if reason.category == category && reason.subject.starts_with("K3: "))
            );
        }
    }

    #[test]
    fn replay_installs_resource_owner_but_never_turns_missing_sources_into_prepared() {
        use crate::server::reader_apply::enrollment::{self, Expect};
        let (env, _, bytes) = enrollment::tests::fixture();
        let verified =
            enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
        let target = verified.target();
        let binding = closure::Binding {
            operation: "operation".into(),
            lifecycle_generation: 7,
            epoch: target.epoch,
            writer: target.writer_id.clone(),
            nonce: target.startup_attempt_nonce.clone(),
            binding_generation: target.memory_binding_generation,
            authority: closure::Authority::NoReadersAuthorization(closure::ObjectRef {
                name: "seed/no-readers-authorization.json".into(),
                sha256: "a".repeat(64),
                etag: "seed-etag".into(),
            }),
        };
        let adapter = ClosureAdapter::verified(env.sets.clone(), verified, &binding)
            .unwrap_or_else(|_| panic!("fresh K1 construction"));
        let a = closure::Owner {
            owner_digest: "a".repeat(64),
            fence: 1,
        };
        let b = closure::Owner {
            owner_digest: "b".repeat(64),
            fence: 2,
        };
        assert!(matches!(
            adapter.resume(&binding, &a),
            Ok(closure::Resumed::NotStarted)
        ));
        assert!(matches!(
            adapter.begin(&binding, &a),
            Err(PortError::Pending(_))
        ));
        assert!(matches!(
            adapter.resume(&binding, &b),
            Ok(closure::Resumed::NotStarted)
        ));
        assert!(
            matches!(adapter.resume(&binding, &a), Err(PortError::Pending(reason)) if reason.category == "Changed")
        );
        let mut foreign = binding.clone();
        foreign.operation.push_str("-foreign");
        assert!(
            matches!(adapter.begin(&foreign, &b), Err(PortError::Pending(reason)) if reason.category == "Changed")
        );
    }

    fn identity(binding: &closure::Binding) -> contract::SuffixIdentity {
        contract::SuffixIdentity {
            tenant: "c".repeat(32),
            operation_id: binding.operation.clone(),
            phase_two_id: "phase-two".into(),
            request_digest: "0".repeat(64),
            target_digest: "1".repeat(64),
            authority_store_id: "store".into(),
            authority_prefix: "vlite/prod/".into(),
            lifecycle_generation: binding.lifecycle_generation,
            attempt: "test-attempt".into(),
            fence: 1,
            reservation_id: "reservation".into(),
            reservation_generation: 1,
            transfer_receipt: "2".repeat(64),
            context_digest: "3".repeat(64),
            measurement_profile: "test-profile".into(),
        }
    }

    #[test]
    fn absent_binding_carries_exact_startup_into_every_backend_and_supersedes_a() {
        use closure::ClosurePort;
        let (env, verified, binding, inputs, authorizer, startup) =
            closure::production::tests::adapter_fixture();
        let adapter = ClosureAdapter::verified(env.sets.clone(), verified, &binding)
            .unwrap_or_else(|_| panic!("verified adapter"))
            .with_absent(Arc::new(inputs.clone()))
            .with_no_readers(authorizer);
        assert!(matches!(
            adapter
                .connected()
                .unwrap_or_else(|_| panic!("connected"))
                .configured()
                .unwrap_or_else(|_| panic!("configured"))
                .plan(),
            Err(closure::ClosureError::Changed(_))
        ));
        let identity = identity(&binding);
        adapter
            .binding(&identity, &startup)
            .unwrap_or_else(|_| panic!("authentic startup"));
        let mut changed = startup.clone();
        changed.first_head = None;
        assert!(matches!(
            adapter.binding(&identity, &changed),
            Err(PortError::Pending(_))
        ));
        adapter
            .binding(&identity, &startup)
            .unwrap_or_else(|_| panic!("same startup"));
        let owner = closure::Owner {
            owner_digest: "a".repeat(64),
            fence: 1,
        };
        assert!(matches!(
            adapter.resume(&binding, &owner),
            Ok(closure::Resumed::NotStarted)
        ));
        let held = adapter
            .begin(&binding, &owner)
            .unwrap_or_else(|_| panic!("Prepared"));
        let first = held.route().generation;
        inputs.advance_route();
        let held = adapter
            .supersede(held)
            .unwrap_or_else(|_| panic!("superseded"));
        assert_eq!(held.route().generation, first + 1);
        let resolved = adapter.finish(held).unwrap_or_else(|_| panic!("Closed"));
        assert_eq!(resolved.route().generation, first + 1);
        assert!(matches!(
            resolved.kind(),
            closure::ClosureKind::NoReadersRequired(_)
        ));
        assert!(matches!(
            adapter.resume(&binding, &owner),
            Ok(closure::Resumed::Closed(_))
        ));
    }

    #[test]
    fn held_owner_not_last_installed_owner_controls_finish_and_supersede() {
        for effect in ["finish", "supersede"] {
            let (env, verified, binding, inputs, authorizer, startup) =
                closure::production::tests::adapter_fixture();
            let adapter = ClosureAdapter::verified(env.sets.clone(), verified, &binding)
                .unwrap_or_else(|_| panic!("verified adapter"))
                .with_absent(Arc::new(inputs))
                .with_no_readers(authorizer);
            adapter
                .binding(&identity(&binding), &startup)
                .unwrap_or_else(|_| panic!("binding"));
            let x = closure::Owner {
                owner_digest: "a".repeat(64),
                fence: 1,
            };
            let y = closure::Owner {
                owner_digest: "b".repeat(64),
                fence: 2,
            };
            let held = adapter
                .begin(&binding, &x)
                .unwrap_or_else(|_| panic!("Prepared X"));
            assert_eq!(held.owner(), &x);
            assert!(matches!(
                adapter.resume(&binding, &y),
                Ok(closure::Resumed::Prepared(_))
            ));
            let names = env.meta.names();
            let heads = names
                .iter()
                .filter(|name| name.contains("/reader-closures/") && name.ends_with("/head.json"))
                .collect::<Vec<_>>();
            assert_eq!(heads.len(), 1);
            let before = env.meta.raw(heads[0]).unwrap();
            let before_etag = env.meta.get(heads[0], 1024 * 1024).unwrap().etag;
            let outcome = match effect {
                "finish" => adapter.finish(held).map(|_| ()),
                "supersede" => adapter.supersede(held).map(|_| ()),
                _ => unreachable!(),
            };
            assert!(matches!(outcome, Err(PortError::Pending(_))));
            assert_eq!(
                env.meta.raw(heads[0]).unwrap(),
                before,
                "no effect attributed to Y"
            );
            assert_eq!(
                env.meta.get(heads[0], 1024 * 1024).unwrap().etag,
                before_etag,
                "even an identical takeover write under Y is forbidden"
            );
        }
    }
}
