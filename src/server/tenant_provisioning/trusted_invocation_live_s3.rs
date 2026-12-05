//! DD-009 decision 41, P5 (`dd009-e7-scope.md`, section 17): G's live
//! readers over S3's P4 readers. **Owner: S3.** This file and its tests are
//! S3's. Lane I reviews and integrates them.
//!
//! Each reader delegates to P4's readers (`d9_readers::{wp_b1, provenance,
//! prerequisite}`; `dd009-s3-d9-p4.md`, "What P5 passes") over the
//! invocation's trusted context:
//! - `verify_wp_b1`: `invocation.sets()`, the binding's scope
//!   (`invocation.binding()`) and `invocation.archive_target_bytes()`;
//! - `acceptance_provenance`: the evidence pair, `invocation.evidence()`,
//!   whose prefix may be `""` (P4's `revocation_marker`, ruling F.5);
//! - `verify_prerequisite`: `prerequisite::verify_prerequisite` with the
//!   compiled W1b (`super::acceptor_policy()`), and G's evidence reader as
//!   its `read`, `|artifact, max| invocation.read_evidence(artifact, max)`:
//!   `artifact()`'s checks at P4's bound, 64 MiB for a raw job log
//!   (`text/plain`) and 1 MiB otherwise. Its protocols are
//!   `reader_apply::closure::production::CR_S4_1_PROTOCOL` and
//!   `cloud_backup::work::S3B2_PROTOCOL`.
//!
//! The readers are the same at both of G's call points. Until S3 wires a
//! reader, it refuses `qualification_missing`, naming its input.

use super::{TrustedInvocation, unauthentic};
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, D9Candidate, Prerequisite,
    },
};

/// G's `acceptance_provenance(binding, name, bytes, revision)`: P4's
/// `acceptance_provenance` over the evidence pair.
pub(super) fn acceptance_provenance(
    _: &TrustedInvocation,
    _: &CampaignBinding,
    _: &str,
    _: &[u8],
    _: &str,
) -> Result<(), ApiError> {
    Err(unauthentic(
        "authentication of the acceptance's publisher and protected create-only retention",
    ))
}

/// G's `verify_prerequisite(binding, prerequisite)`: P4's
/// `verify_prerequisite` under the compiled W1b.
pub(super) fn verify_prerequisite(
    _: &TrustedInvocation,
    _: &CampaignBinding,
    _: &Prerequisite,
) -> Result<(), ApiError> {
    Err(unauthentic("accepted S2 C, S3 B2 or CR-S4-1 capability"))
}

/// G's `verify_wp_b1(candidate)`: P4's `verify_wp_b1` over the
/// invocation's sets, scope and archive target bytes.
pub(super) fn verify_wp_b1(_: &TrustedInvocation, _: &D9Candidate) -> Result<(), ApiError> {
    Err(unauthentic(
        "WP-B1 verification of the candidate's seed-origin chain",
    ))
}
