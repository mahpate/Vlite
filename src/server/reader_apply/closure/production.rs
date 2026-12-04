//! DD-009 E7, packet K (CR-S4-1): the trusted K3 backend.
//!
//! [`Backend`] is K3's production `ClosurePort` and `ClosureIndex` for one
//! binding. Its resource protocol is a retained per-binding CAS ledger. The
//! authoritative head of that ledger holds the current owner and fence, the
//! index chain, and the hold and release state, and immutable payloads are
//! indexed through it.
//! - Takeover changes that same head before it returns, so an older
//!   owner's admitted append, hold or release loses its compare-and-swap.
//! - A release compares the exact content and the current owner atomically
//!   at the ledger. A separate check followed by an unconditional delete is
//!   forbidden.
//! - A source that cannot honour this fence leaves its branch Unavailable.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): construction and every method
//! refuse (`Unavailable`) until packet K implements them. K3's algorithms
//! and encodings above are unchanged.
#![allow(dead_code)]

use super::*;

const UNWIRED: &str = "DD-009 E7 packet K: the trusted K3 backend is not implemented yet";

/// K3's production ports for one binding (packet K). Only
/// [`Backend::verified`] makes one.
pub(in crate::server) struct Backend {
    _verified: (),
}

impl Backend {
    /// K's verified construction (frozen by item 0). The trusted backend
    /// for `binding`'s index, checkpoints and holds over the connected
    /// archive `sets`. It keeps K1's opaque `verified` proof and the
    /// binding's tagged authority, and it re-verifies sources on every
    /// call. Refuses until packet K implements it.
    pub(in crate::server) fn verified(
        sets: &cloud::Sets,
        verified: &VerifiedEnrollment,
        binding: &Binding,
    ) -> Result<Self> {
        let _ = (sets, verified, binding);
        Err(ClosureError::Unavailable(UNWIRED))
    }

    /// K's fenced takeover (frozen by item 0). Installs `owner` at the
    /// binding's ledger head, retiring every older owner's admitted
    /// writes, and reads it back before any replay. Refuses until packet K
    /// implements it.
    pub(in crate::server) fn take_over(&self, owner: &Owner) -> Result<()> {
        let _ = owner;
        Err(ClosureError::Unavailable(UNWIRED))
    }
}

impl ClosurePort for Backend {
    fn plan(&self) -> Result<Plan> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn enrollment(&self, _: &str) -> Result<(Vec<u8>, String)> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn pin_names(&self) -> Result<Vec<String>> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn pin_object(&self, _: &str) -> Result<(Vec<u8>, String)> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn closure(&self, _: &HeadRef) -> Result<ReferenceClosure> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn hold(&self, _: &str, _: &ReferenceClosure, _: &str) -> Result<HeldReference> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn held(&self, _: &str) -> Result<Option<HeldReference>> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn release(&self, _: &HeldReference, _: &Binding, _: &Owner) -> Result<()> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn serving(&self, _: &str) -> Result<Serving> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn route(&self) -> Result<Route> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn drain(&self) -> Result<DrainProof> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn read_drain(&self) -> Result<DrainProof> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn journal(&self, _: &str, _: &[u8]) -> Result<()> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn read_journal(&self, _: &str) -> Result<Vec<u8>> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
}

impl ClosureIndex for Backend {
    fn owner(&self, _: &Binding) -> Result<Owner> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn entries(&self, _: &Binding) -> Result<Vec<Entry>> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
    fn append(&self, _: &Entry) -> Result<()> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
