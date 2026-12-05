//! DD-009 decision 41, P5 (`dd009-e7-scope.md`, section 17): G's live
//! readers over S2's evidence. **Owner: S2.** This file and its tests are
//! S2's. Lane I reviews and integrates them.
//!
//! Each reader delegates to P2's readers (`d9_readers::{runtime,
//! capacity}`; `dd009-s2-d9-readers.md`, "P5's delegations") over the
//! invocation's trusted context:
//! - the authority pair, `invocation.authority()`: the successor's
//!   authority record and attempt membership;
//! - the evidence pair, `invocation.evidence()`, under W1b's
//!   `locators.image_receipt` (`super::acceptor_policy()`): W7's image
//!   receipt;
//! - the binding, `invocation.binding()`: its `run_id` and
//!   `candidate_commit`;
//! - G's call point, `invocation.call_point()`. At publication, mode (a)
//!   reads the candidate's retained capacity file,
//!   `invocation.retained_capacity()`, through `invocation.artifact()`
//!   (`LiveBindings`);
//! - the trusted clock, `invocation.now_unix_ms()`.
//!
//! Every invocation is at `work`'s call point (mode (b)) unless
//! d9-accept's assembler sets publication (`at_publication`). Until S2
//! wires a reader, it refuses `qualification_missing`, naming its input.

use super::{TrustedInvocation, unauthentic};
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{D9Candidate, Runtime},
    writer_authority::image::capacity::CapacityFile,
};

/// G's `runtime()`: P2's `runtime_observation` over W7's image receipt,
/// this process and the successor at G's call point.
pub(super) fn runtime(_: &TrustedInvocation) -> Result<Runtime, ApiError> {
    Err(unauthentic(
        "observation of the running image's admitted digest",
    ))
}

/// G's `capacity_file()`: P2's `capacity_bytes` at G's call point.
pub(super) fn capacity_file(_: &TrustedInvocation) -> Result<Vec<u8>, ApiError> {
    Err(unauthentic(
        "admitted capacity file of the successor (S2's evidence)",
    ))
}

/// G's `verify_capacity(candidate, capacity)`: P2's `verify_capacity`
/// against the successor, with the candidate's retained measurement and
/// approved record, and in mode (b) `s2-c`'s live fact.
pub(super) fn verify_capacity(
    _: &TrustedInvocation,
    _: &D9Candidate,
    _: &CapacityFile,
) -> Result<(), ApiError> {
    Err(unauthentic(
        "accepted measurement, envelope and live volume sample (S2)",
    ))
}
