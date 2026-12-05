//! DD-009 decision 41, P5 (`dd009-e7-scope.md`, section 17): G's live
//! readers over S2's evidence. **Owner: S2.** This file and its tests are
//! S2's. Lane I reviews and integrates them.
//!
//! Each reader delegates to P2's readers (`d9_readers::{runtime,
//! capacity}`; `dd009-s2-d9-readers.md`, "P5's delegations") over the
//! invocation's trusted context:
//! - the authority pair, `invocation.authority()`: the successor's
//!   authority record and attempt membership, read afresh by every reader
//!   under the pair's prefix;
//! - the evidence pair, `invocation.evidence()`, under W1b's
//!   `locators.image_receipt` (`super::acceptor_policy()`): W7's image
//!   receipt;
//! - the binding, `invocation.binding()`: its `run_id`, `candidate_commit`
//!   and, for `s2-c`'s live fact, `binary_sha256`;
//! - G's call point, `invocation.call_point()`. At publication, mode (a)
//!   reads the candidate's retained capacity file,
//!   `invocation.retained_capacity()`, through G's `artifact()`
//!   (`LiveBindings`, 1 MiB). At `work`'s call point there is none, so
//!   asking for it refuses: P2 asks only in mode (a), which needs
//!   publication;
//! - the candidate's retained measurement and approved record, through G's
//!   `artifact()`, and W1b's `capacity.approved_records`;
//! - the trusted clock, `invocation.now_unix_ms()`, read after the
//!   successor.
//!
//! Every invocation is at `work`'s call point (mode (b)) unless
//! d9-accept's assembler sets publication (`at_publication`). Nothing is
//! cached between calls: each reader resolves the successor again.

use super::{
    super::d9_readers::{
        capacity::{self, Approval, Successor, missing},
        runtime::{Process, read_image_receipt, runtime_observation},
    },
    LiveBindings, TrustedInvocation, acceptor_policy,
};
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{D9Candidate, Runtime},
    writer_authority::image::capacity::CapacityFile,
};

#[cfg(test)]
#[path = "trusted_invocation_live_s2_tests.rs"]
mod tests;

/// G's `runtime()`: P2's `runtime_observation` over W7's image receipt,
/// this process, observed now, and the successor at G's call point.
pub(super) fn runtime(invocation: &TrustedInvocation) -> Result<Runtime, ApiError> {
    runtime_of(invocation, &Process::observe)
}

/// [`runtime`] with `observe` observing the running process: its tests'
/// seam. W7 is read first, then the process, then the successor.
fn runtime_of(
    invocation: &TrustedInvocation,
    observe: &dyn Fn() -> Process,
) -> Result<Runtime, ApiError> {
    let binding = invocation.binding();
    let evidence = invocation.evidence();
    let receipt = read_image_receipt(
        evidence.store.as_ref(),
        &format!(
            "{}{}",
            evidence.scope.prefix,
            acceptor_policy()?.locators.image_receipt
        ),
    )?;
    runtime_observation(
        &receipt,
        &binding.run_id,
        &binding.candidate_commit,
        &observe(),
        &successor(invocation)?,
    )
}

/// G's `capacity_file()`: P2's `capacity_bytes` at G's call point.
pub(super) fn capacity_file(invocation: &TrustedInvocation) -> Result<Vec<u8>, ApiError> {
    let authority = invocation.authority();
    capacity::capacity_bytes(
        authority.store.clone(),
        &authority.scope.prefix,
        invocation.call_point(),
        &|| retained_file(invocation),
    )
}

/// G's `verify_capacity(candidate, capacity)`: P2's `verify_capacity`
/// against the successor, with the candidate's retained measurement and
/// approved record, W1b's approved records and the trusted clock. In mode
/// (b) that includes the claimed member's claim-time sample; `s2-c`'s live
/// fact is [`s2c_live_fact`].
pub(super) fn verify_capacity(
    invocation: &TrustedInvocation,
    candidate: &D9Candidate,
    file: &CapacityFile,
) -> Result<(), ApiError> {
    verify_listed(
        invocation,
        candidate,
        file,
        &acceptor_policy()?.capacity.approved_records,
    )
}

/// [`verify_capacity`] against `approved_records`: its tests' seam, since
/// the draft W1b lists no record.
fn verify_listed(
    invocation: &TrustedInvocation,
    candidate: &D9Candidate,
    file: &CapacityFile,
    approved_records: &[String],
) -> Result<(), ApiError> {
    let successor = successor(invocation)?;
    let measurement = LiveBindings::artifact(invocation, &candidate.capacity.measurement)?;
    let approved_record = LiveBindings::artifact(invocation, &candidate.capacity.approved_record)?;
    capacity::verify_capacity(
        &successor,
        file,
        &Approval {
            measurement: &measurement,
            approved_record: &approved_record,
            approved_records,
            now_unix_ms: invocation.now_unix_ms()?,
        },
    )
}

/// `s2-c`'s live fact (decision 41 section 1.6): P2's `s2c_live_fact`
/// over the successor at G's call point and the binding's executable. In
/// mode (b) the claimed member is a disposable-v1 writer of the admitted
/// file running that executable; mode (a) has no live fact.
#[cfg_attr(not(test), allow(dead_code))] // Lane I composes it into `verify_prerequisite` for `s2-c`.
pub(super) fn s2c_live_fact(invocation: &TrustedInvocation) -> Result<(), ApiError> {
    capacity::s2c_live_fact(&successor(invocation)?, &invocation.binding().binary_sha256)
}

/// P2's successor at G's call point, read afresh from the authority pair.
fn successor(invocation: &TrustedInvocation) -> Result<Successor, ApiError> {
    let authority = invocation.authority();
    capacity::successor(
        authority.store.clone(),
        &authority.scope.prefix,
        invocation.call_point(),
        &|| retained_file(invocation),
    )
}

/// The candidate's retained capacity file, through G's `artifact()`: only
/// at d9-accept's publication. At `work`'s call point there is none.
fn retained_file(invocation: &TrustedInvocation) -> Result<Vec<u8>, ApiError> {
    match invocation.retained_capacity() {
        Some(file) => LiveBindings::artifact(invocation, file),
        None => Err(missing(
            "capacity: work's call point has no retained capacity file (mode (b) only)",
        )),
    }
}
