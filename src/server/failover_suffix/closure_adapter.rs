//! E5 replay over the resource-fenced K3 ledger; no production enablement.
#![allow(dead_code)]

use super::{
    contract,
    driver::{ClosureReplayPort, PortError},
};
use crate::server::{
    ApiError, cloud_backup as cloud,
    reader_apply::{closure, enrollment::VerifiedEnrollment},
};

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
    owner: std::sync::Mutex<Option<closure::Owner>>,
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
                owner: std::sync::Mutex::new(None),
            }),
        })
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
        *connected
            .owner
            .lock()
            .map_err(|_| pending(closure::ClosureError::Unavailable("adapter owner")))? =
            Some(owner.clone());
        Ok((connected, backend))
    }

    fn current(&self) -> Result<(&Connected, closure::production::Backend<'_>), PortError> {
        let connected = self.connected()?;
        let owner = connected
            .owner
            .lock()
            .map_err(|_| pending(closure::ClosureError::Unavailable("adapter owner")))?
            .clone()
            .ok_or_else(|| pending(closure::ClosureError::Changed("replay owner not installed")))?;
        Ok((connected, connected.backend(&owner)?))
    }
}

impl Connected {
    fn backend(
        &self,
        owner: &closure::Owner,
    ) -> Result<closure::production::Backend<'_>, PortError> {
        let backend =
            closure::production::Backend::verified(&self.sets, &self.verified, &self.binding)
                .map_err(pending)?;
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
        let backend =
            closure::production::Backend::verified(&connected.sets, &connected.verified, binding)
                .map_err(pending)?;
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
        let (c, backend) = self.current()?;
        held.supersede(&backend, &backend, &c.sets, &c.verified)
            .map_err(pending)
    }

    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        let (c, backend) = self.current()?;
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
}
