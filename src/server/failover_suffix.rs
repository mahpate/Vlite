//! DD-009 slice E: the production suffix of a managed transfer, steps 7-10
//! after T (decisions 23(e) and 23(f); design report 8e76c355 with rulings
//! D1-D10). E0 declares this facade. E1 (the contract and the journal), E2
//! (the landed gate), E3 (K3 replay), E4 (the transfer route), E5 (the
//! driver) and E6 (the seal and the release) fill it in, against the
//! signatures `dd009-s5-prefix.md` ("Slice E0") publishes.
//!
//! - Authority (ruling D1): the suffix acts only under `SuffixOwned`, the
//!   suffix-only ownership of a transfer's operation journal that only
//!   `Operations::claim_suffix` (`tenant_provisioning::suffix_journal`)
//!   makes, from a `TransferLanded` (T sealed `TransferPrepared` and read
//!   back) and the predecessor fence its caller observed. It carries no
//!   `Fence`, so it never reaches steps 1-6, an ARM step or T, and the
//!   journal refuses every generic claim, change and seal of an operation
//!   its suffix owns (`operation_suffix_only`).
//! - Effects (ruling D2): each effect after T is fenced at its resource
//!   (the guard handoff, the route compare-and-swap, K3's holds and
//!   releases, S6's ledger appends, the terminal and the release), not by
//!   the journal alone, and an ARM step still needs `ActuatorStopped`.
//! - Outcome: a run ends in a [`SuffixResult`]. [`SuffixResult::Pending`]
//!   holds custody (no terminal, no release); [`SuffixResult::Complete`]
//!   carries a [`ResolvedSuffixCompletion`], which only the driver makes,
//!   from evidence it resolved itself, and only the transfer seal takes.
//!   There is no unit success.
//! - Production (ruling D9): no suffix runs until S2 slice C, S3 B2, the
//!   trusted CR-S4-1 producer, measured capacity and S7 process evidence
//!   exist, so a transfer with a head keeps its slot held.

/// E7 packet A: S3's admission adapter is E5's admission port.
#[cfg(test)]
#[path = "failover_suffix/admission_adapter_tests.rs"]
mod admission_adapter_tests;
/// E7 packet K: the closure replay port.
#[path = "failover_suffix/closure_adapter.rs"]
mod closure_adapter;
/// E1: the suffix's strict, versioned contract.
#[path = "failover_suffix/contract.rs"]
pub(in crate::server) mod contract;
/// E5: the ordered driver over the suffix's ports.
#[path = "failover_suffix/driver.rs"]
pub(in crate::server) mod driver;
/// E7 lane I: the production composition of the suffix's ports and run.
#[path = "failover_suffix/production.rs"]
pub(in crate::server) mod production;
/// E7 packet G: D9's typed qualification.
#[path = "failover_suffix/qualification.rs"]
pub(in crate::server) mod qualification;
/// E7 packet R: the route and handoff ports.
#[path = "failover_suffix/route_adapter.rs"]
mod route_adapter;
/// E7 packet S: the startup port.
#[path = "failover_suffix/startup_adapter.rs"]
mod startup_adapter;
/// S2's offline world (`tenant_provisioning/suffix_world.rs`) drives the
/// startup port directly. Test-only, and the module stays private.
#[cfg(test)]
pub(in crate::server) use startup_adapter::{ClaimHistory, MembershipClaimHistory, StartupAdapter};

/// Where a transfer's suffix stands after a run.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server) enum SuffixResult {
    /// Not complete: the slot, the guard and the reservation stay held, and
    /// nothing is sealed or released.
    Pending(SuffixPending),
    /// Every step resolved from fresh evidence. Only the transfer seal (E6)
    /// takes it.
    Complete(ResolvedSuffixCompletion),
}

/// Why a suffix is pending. It grants nothing, so any step may report it;
/// the durable Pending record is the journal's (E1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct SuffixPending {
    pub(in crate::server) reason: &'static str,
}

/// A transfer's suffix resolved complete: the evidence the transfer seal
/// binds (E6). Only the driver makes one (E5), so its fields stay private
/// to this facade and its children.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server) struct ResolvedSuffixCompletion {
    _resolved: (),
    digest: String,
}

impl ResolvedSuffixCompletion {
    pub(in crate::server) fn digest(&self) -> &str {
        &self.digest
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(digest: String) -> Self {
        Self {
            _resolved: (),
            digest,
        }
    }
}
