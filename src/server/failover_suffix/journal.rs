//! DD-009 slice E: the transfer suffix's part of the operation journal.
//! The file sits with the suffix's other files (`failover_suffix.rs`), but
//! the module is a child of `tenant_provisioning`, so its methods reuse the
//! journal's private compare-and-swap, fence and high-water helpers rather
//! than a second owner store (ruling D1; design report 8e76c355, 2.1).
//!
//! E0 declares only the persisted state, [`SuffixState`], and the journal
//! already refuses every generic claim, change and seal of an operation
//! that has it (`operation_suffix_only`). E1 adds the suffix-only claim and
//! the event chain here (`Operations::claim_suffix`, `append_suffix_event`,
//! `read_suffix_events` and `close_transfer_suffix`), with the signatures
//! that `dd009-s5-prefix.md` ("Slice E0") publishes. Until then nothing
//! sets the state, so no suffix runs (ruling D9).
use super::*;

/// A transfer suffix's state in its operation journal (`Journal::suffix`):
/// the landed T it was claimed from. Its presence puts the operation in
/// suffix-only mode for good. Its schema is
/// `vlite.tenant-deployment.transfer-suffix.v1`. E1 may add fields, each
/// optional, so that a state written with only these four still reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixState {
    pub(super) schema: String,
    /// The transfer's phase-two operation: its sealed `TransferPrepared`
    /// record is T.
    pub(super) phase_two_id: String,
    /// The lifecycle generation the transfer's target binds (L).
    pub(super) lifecycle_generation: u64,
    /// The transfer receipt: the SHA-256 of T's exact sealed bytes
    /// (`TransferLanded::receipt`), not phase two's terminal digest.
    pub(super) transfer_receipt: String,
}
