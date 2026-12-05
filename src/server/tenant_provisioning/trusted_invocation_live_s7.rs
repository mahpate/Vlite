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
//! The reader is wired identically at both of G's call points. P3's
//! refusals and the evidence reader's errors pass through unchanged.

use super::TrustedInvocation;
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, S7Evidence,
    },
    tenant_provisioning::d9_readers::s7::{S7Expectation, verify_s7_result},
};

/// G's `verify_s7(binding, s7)`: P3's `verify_s7_result` under the
/// compiled W1b.
pub(super) fn verify_s7(
    invocation: &TrustedInvocation,
    binding: &CampaignBinding,
    s7: &S7Evidence,
) -> Result<(), ApiError> {
    let policy = super::acceptor_policy()?;
    let required: Vec<_> = policy
        .s7
        .required_cases
        .iter()
        .map(|case| (case.target.as_str(), case.case.as_str()))
        .collect();
    let expected = S7Expectation {
        repository: &policy.repository,
        workflow_path: &policy.s7.workflow_path,
        job_name: &policy.s7.job_name,
        required: &required,
    };
    verify_s7_result(binding, s7, &expected, &|artifact, max| {
        invocation.read_evidence(artifact, max)
    })
}

#[cfg(test)]
#[path = "trusted_invocation_live_s7_tests.rs"]
mod tests;
