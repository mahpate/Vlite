//! DD-009 decision 41, P5 (`dd009-e7-scope.md`, section 17): G's live S7
//! reader. **Owner: the pool, on lane I's brief; S7a reviews.** Lane I
//! integrates it.
//!
//! `verify_s7` delegates to P3's `s7::verify_s7_result` over the
//! invocation's trusted context:
//! - the binding, `invocation.binding()`;
//! - the compiled W1b's `s7` section (`super::acceptor_policy()`);
//! - its reads through G's evidence reader,
//!   `|artifact, max| invocation.read_evidence(artifact, max)`:
//!   `artifact()`'s checks at P3's bound, 64 MiB for the raw job log
//!   (`text/plain`), and 1 MiB for the W2 result and the raw run and job
//!   objects (decision 41, W2).
//!
//! The reader is the same at both of G's call points. Until it is wired, it
//! refuses `qualification_missing`, naming its input.

use super::{TrustedInvocation, unauthentic};
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, S7Evidence,
    },
};

/// G's `verify_s7(binding, s7)`: P3's `verify_s7_result` under the
/// compiled W1b.
pub(super) fn verify_s7(
    _: &TrustedInvocation,
    _: &CampaignBinding,
    _: &S7Evidence,
) -> Result<(), ApiError> {
    Err(unauthentic("immutable S7 CI provenance"))
}
