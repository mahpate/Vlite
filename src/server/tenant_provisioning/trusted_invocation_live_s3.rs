//! DD-009 decision 41, P5 (`dd009-e7-scope.md`, section 17): G's live
//! readers over S3's P4 readers. **Owner: S3.** This file and its tests are
//! S3's. Lane I reviews and integrates them.
//!
//! Each reader delegates to P4's reader (`d9_readers::{wp_b1, provenance,
//! prerequisite}`; `dd009-s3-d9-p4.md`, "What P5 passes") over the
//! invocation's trusted context, and is the same at both of G's call points:
//! - `verify_wp_b1`: P4's `verify_wp_b1` over `invocation.sets()`, the
//!   trusted binding's scope (`invocation.binding()`, never the
//!   candidate's) and `invocation.archive_target_bytes()`, the exact bytes
//!   `connect` read;
//! - `acceptance_provenance`: P4's `acceptance_provenance` for G's binding
//!   and name, over the evidence pair, `invocation.evidence()`: its store,
//!   and its prefix as the W5 revocation markers' root, `""` or ending in
//!   `/` (P4's `revocation_marker`, ruling F.5);
//! - `verify_prerequisite`: P4's `verify_prerequisite` under the compiled
//!   W1b (`super::acceptor_policy()`), with G's evidence reader as its
//!   `read`, `|artifact, max| invocation.read_evidence(artifact, max)`:
//!   `artifact()`'s checks at the bound P4 or P3 asks for, 64 MiB for a raw
//!   job log (`text/plain`) and 1 MiB otherwise. A refusal from the reader
//!   passes through unchanged. Its protocols are
//!   `reader_apply::closure::production::CR_S4_1_PROTOCOL` and
//!   `cloud_backup::work::S3B2_PROTOCOL`. In mode (b), `s2-c` also needs
//!   S2's live member fact (`live_s2::s2c_live_fact`), which lane I composes
//!   in; this reader is P4's check only.
//!
//! G passes the trusted binding to `acceptance_provenance`, and to
//! `verify_prerequisite` the candidate's binding after checking it is the
//! trusted one. Every refusal is G's 409 `qualification_missing`.

use super::TrustedInvocation;
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, D9Candidate, Prerequisite,
    },
    tenant_provisioning::d9_readers::{policy::AcceptorPolicy, prerequisite, provenance, wp_b1},
};

/// G's `acceptance_provenance(binding, name, bytes, revision)`: P4's
/// `acceptance_provenance` for G's binding and name, against the W5
/// revocation markers in the evidence pair, under its prefix. G checks the
/// bytes and revision it read back; option A's provenance doesn't use them.
pub(super) fn acceptance_provenance(
    invocation: &TrustedInvocation,
    binding: &CampaignBinding,
    name: &str,
    _: &[u8],
    _: &str,
) -> Result<(), ApiError> {
    let evidence = invocation.evidence();
    provenance::acceptance_provenance(
        binding,
        name,
        evidence.store().as_ref(),
        &evidence.scope().prefix,
    )
}

/// G's `verify_prerequisite(binding, prerequisite)`: P4's
/// `verify_prerequisite` under the compiled W1b.
pub(super) fn verify_prerequisite(
    invocation: &TrustedInvocation,
    binding: &CampaignBinding,
    prerequisite: &Prerequisite,
) -> Result<(), ApiError> {
    verify_prerequisite_under(
        invocation,
        binding,
        prerequisite,
        &super::acceptor_policy()?,
    )
}

/// P4's `verify_prerequisite` under `policy`, reading each retained artifact
/// through G's evidence reader within the bound P4 or P3 asks for.
fn verify_prerequisite_under(
    invocation: &TrustedInvocation,
    binding: &CampaignBinding,
    prerequisite: &Prerequisite,
    policy: &AcceptorPolicy,
) -> Result<(), ApiError> {
    prerequisite::verify_prerequisite(binding, prerequisite, policy, &|artifact, max| {
        invocation.read_evidence(artifact, max)
    })
}

/// G's `verify_wp_b1(candidate)`: P4's `verify_wp_b1` over the invocation's
/// sets, the trusted binding's scope and the archive target bytes `connect`
/// read, with a staged bootstrap transfer's `route_receipt_digest` (R-AUDIT-F5).
pub(super) fn verify_wp_b1(
    invocation: &TrustedInvocation,
    candidate: &D9Candidate,
) -> Result<(), ApiError> {
    wp_b1::verify_wp_b1(
        invocation.sets(),
        &invocation.binding().scope,
        invocation.archive_target_bytes(),
        &candidate.wp_b1,
        invocation.not_activated_route_receipt(),
    )
}

#[cfg(test)]
#[path = "trusted_invocation_live_s3_tests.rs"]
mod tests;
