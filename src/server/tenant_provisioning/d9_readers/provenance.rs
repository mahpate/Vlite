//! DD-009 decision 41 section 1.4 (S3's option A): G's
//! `acceptance_provenance`.
//!
//! The publisher is drv. That rests on the run actor's C4 evidence, which B
//! verifies on every producer call: decision 35(e), as 41(e) amends 35(b) so
//! that the C4 collector and B also refuse any unledgered writer on the
//! operations container. G's composition supplies the acceptor (drv) and this
//! invocation's B-verified C4. This reader requires the rest:
//! 1. the acceptance's name is exactly the binding's acceptance key under the
//!    trusted operations root, the binding's operations prefix (G's
//!    `check_root`);
//! 2. no W5 revocation marker exists for it. The reader makes one bounded GET
//!    of `{evidence prefix}control/v1/revoked/{h}.json` in the actor-only
//!    evidence store, where `{h}` is the key's 64-hex stem and the evidence
//!    prefix is empty or ends with `/`. NotFound passes. A marker with any
//!    bytes refuses, and so does any other read outcome.
//!
//! G reads the acceptance's exact bytes and native revision back from the
//! trusted operations store before it calls this reader. Option A's
//! provenance does not depend on them beyond that.
//!
//! Residuals (decision 41 section 4): the bypass principals, and no WORM.
//!
//! Every refusal is G's 409 `qualification_missing`.

use axum::http::StatusCode;

use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, acceptance_key,
    },
};

/// W5: where the run actor creates revocation markers, under the evidence
/// prefix. W1b's `controls.revoked_prefix` must name exactly this.
pub(in crate::server::tenant_provisioning) const REVOKED_PREFIX: &str = "control/v1/revoked/";
/// G's acceptance keys are `{ACCEPTANCES}{h}.json`.
const ACCEPTANCES: &str = "dd009-d9/acceptances/";
/// A marker is never read for its content, but the read is bounded.
const MAX_MARKER_BYTES: u64 = 64 * 1024;

/// Check the acceptance G read back under `name` for `binding`, against
/// the revocation markers in `evidence`, the actor-only evidence store
/// whose root is `evidence_prefix`.
pub(in crate::server::tenant_provisioning) fn acceptance_provenance(
    binding: &CampaignBinding,
    name: &str,
    evidence: &dyn ObjectStore,
    evidence_prefix: &str,
) -> Result<(), ApiError> {
    let key = acceptance_key(binding)?;
    if name != format!("{}{key}", binding.scope.operations.prefix) {
        return Err(missing(
            "acceptance is not the binding's key under the trusted operations root",
        ));
    }
    match evidence.get(
        &revocation_marker(evidence_prefix, binding)?,
        MAX_MARKER_BYTES,
    ) {
        Err(StoreError::NotFound) => Ok(()),
        Ok(_) => Err(missing("acceptance is revoked")),
        Err(error) => Err(missing(&format!(
            "acceptance revocation marker is unreadable ({error:?})"
        ))),
    }
}

/// W5's revocation marker for `binding`'s acceptance, in the evidence store
/// rooted at `evidence_prefix`: `{evidence_prefix}control/v1/revoked/{h}.json`,
/// where `{h}` is the 64-hex stem of G's acceptance key. The prefix is
/// empty (the container's root) or ends with `/`, as P1's
/// `controls::check_prefix` requires. The S8 harness's per-run evidence
/// target uses `s8/` (`dd009-d9-v1-values.md` F.5, as its erratum amends it).
pub(in crate::server::tenant_provisioning) fn revocation_marker(
    evidence_prefix: &str,
    binding: &CampaignBinding,
) -> Result<String, ApiError> {
    if !evidence_prefix.is_empty() && !evidence_prefix.ends_with('/') {
        return Err(missing(
            "acceptance evidence prefix must be empty or end with /",
        ));
    }
    let key = acceptance_key(binding)?;
    let stem = key
        .strip_prefix(ACCEPTANCES)
        .and_then(|rest| rest.strip_suffix(".json"))
        .ok_or_else(|| missing("acceptance key has no revocation stem"))?;
    Ok(format!("{evidence_prefix}{REVOKED_PREFIX}{stem}.json"))
}

fn missing(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 packet G: D9 {what}; qualification refused before suffix effects"),
    )
}

#[cfg(test)]
#[path = "provenance_tests.rs"]
mod tests;
