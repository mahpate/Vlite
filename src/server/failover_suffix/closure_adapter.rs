//! DD-009 E7, packet K (CR-S4-1): E5's closure replay port.
//!
//! [`ClosureAdapter`] is E5's `ClosureReplayPort` over the trusted K3
//! backend (`reader_apply::closure::production::Backend`). It installs the
//! suffix owner through K3's fenced takeover before any replay, keeps K1's
//! opaque proof and the tagged authority alive, re-verifies sources on
//! every call, and delegates to K3's existing `begin`, `resume`,
//! `supersede`, `finish` and `reresolve` unchanged. It maps an unknown
//! source, index or readback to Pending, never to an empty or digest-only
//! closure.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): every method refuses
//! `qualification_missing` until packet K implements it. A refused
//! `ParentHeld` is dropped with all its protection retained (K3 has no
//! release on drop). Production never constructs the adapter before G's
//! qualification (ruling D9).
#![allow(dead_code)]

use super::{
    contract,
    driver::{ClosureReplayPort, PortError},
};
use crate::server::{ApiError, reader_apply::closure};

fn unwired(verb: &str) -> PortError {
    PortError::Refused(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!(
            "DD-009 E7 packet K: the production K3 {verb} is not implemented yet, so the steps after T do not run"
        ),
    ))
}

/// E5's `ClosureReplayPort` for one suffix-owned transfer (packet K).
pub(super) struct ClosureAdapter {
    _unwired: (),
}

impl ClosureAdapter {
    /// The scaffold. Packet K replaces it with the constructor its tests
    /// need, over `Backend::verified`.
    pub(super) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl ClosureReplayPort for ClosureAdapter {
    fn binding(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        Err(unwired("binding"))
    }

    fn resume(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        Err(unwired("resume"))
    }

    fn begin(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        Err(unwired("begin"))
    }

    fn supersede(&self, _: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        Err(unwired("supersession"))
    }

    fn finish(&self, _: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        Err(unwired("finish"))
    }

    fn reresolve(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
        _: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        Err(unwired("re-resolution"))
    }
}

/// Item 0 pins the scaffold; packet K replaces this with its red-first
/// tests (`dd009-e7-scope.md`).
#[cfg(test)]
mod tests {
    use super::*;

    fn refused<T>(result: Result<T, PortError>) -> bool {
        matches!(result, Err(PortError::Refused(error)) if error.code == "qualification_missing")
    }

    #[test]
    fn item0_the_closure_scaffold_refuses_every_verb_it_can_be_given() {
        let binding = closure::Binding {
            operation: "operation".into(),
            lifecycle_generation: 1,
            epoch: 2,
            writer: "writer".into(),
            nonce: "nonce".into(),
            binding_generation: 1,
            authority: closure::Authority::ReaderEnrollment(closure::ObjectRef {
                name: "enrollment.json".into(),
                sha256: "0".repeat(64),
                etag: "etag".into(),
            }),
        };
        let owner = closure::Owner {
            owner_digest: "a".repeat(64),
            fence: 1,
        };
        let adapter = ClosureAdapter::unwired();
        assert!(refused(adapter.resume(&binding, &owner)));
        assert!(refused(adapter.begin(&binding, &owner)));
        assert!(refused(adapter.reresolve(
            &binding,
            &owner,
            &"0".repeat(64)
        )));
    }
}
