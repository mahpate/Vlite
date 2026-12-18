//! DD-009 decision 41 section 1.3 (S3's reading): G's `verify_wp_b1`.
//!
//! - It runs WP-B1's own pre-claim verifier, `load_no_readers_authorization`,
//!   over the seed origin the trusted invocation resolves:
//!   - the binding's scope, which `connect` equated with the live authority
//!     record;
//!   - the exact bytes of the archive target file the invocation connected
//!     with.
//!
//!   That is the pre-claim use `campaign_binding` and the no-reader sources
//!   already make. The verifier re-reads the whole chain on every call.
//! - The candidate's WP-B1 evidence must be that chain's no-readers
//!   authorization, by its raw SHA-256. The evidence store's copy has its own
//!   name and revision.
//! - Its semantic digest, under G's label `vlite.wp-b1-approval/1`, must be
//!   the chain's original approval digest (`configuration_sha256`), never a
//!   new raw-byte binder.
//! - R-AUDIT-F5 (decision 23(d)), given a staged suffix run's bootstrap
//!   transfer (its slot reserved with no predecessor): the transfer's
//!   `route_receipt_digest` must be [`not_activated_route_receipt_digest`]
//!   of the seed receipt the chain just verified, from that same read. Other
//!   callers pass None and check nothing more.
//!
//! WP-B1's four-argument verifier, which needs the successor's enrollment and
//! K3's plan, stays the post-claim obligation of B and K, unchanged.
//!
//! Every refusal, including a pending or unreadable chain, is G's 409
//! `qualification_missing`.

use axum::http::StatusCode;

use crate::server::{
    ApiError,
    cloud_backup::{Sets, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{EvidenceRef, Scope},
    tenant_provisioning::seed::no_readers_authorization::{
        ResolvedSeedOrigin, load_no_readers_authorization,
    },
};

/// G's label for WP-B1's semantic approval digest (`check_candidate`).
const APPROVAL_PROTOCOL: &str = "vlite.wp-b1-approval/1";

/// Decision 23(d)'s label for a never-activated tenant's route receipt digest.
const NOT_ACTIVATED_PROTOCOL: &str = "vlite.not-activated/1";

/// Verify the candidate's WP-B1 evidence `wp_b1` against the authentic
/// seed-origin chain of `scope` (the trusted binding's) in `sets` (the
/// connected authority and archive), given `archive_target_bytes`, the
/// archive target file's exact bytes, and, for a staged bootstrap transfer,
/// its `route_receipt_digest` `not_activated`.
pub(in crate::server::tenant_provisioning) fn verify_wp_b1(
    sets: &Sets,
    scope: &Scope,
    archive_target_bytes: &[u8],
    wp_b1: &EvidenceRef,
    not_activated: Option<&str>,
) -> Result<(), ApiError> {
    let proof = load_no_readers_authorization(&ResolvedSeedOrigin::from_transfer(
        sets,
        &scope.tenant_id,
        &scope.installation_id,
        &scope.scope_id,
        &scope.lineage,
        archive_target_bytes,
    ))
    .map_err(|error| missing(&format!("WP-B1 seed-origin chain refused ({error:?})")))?;
    if proof.reference().sha256 != wp_b1.artifact.raw_sha256 {
        return Err(missing(
            "WP-B1 evidence is not the seed origin's no-readers authorization",
        ));
    }
    match &wp_b1.semantic_digest {
        Some(digest)
            if digest.protocol == APPROVAL_PROTOCOL
                && digest.value == proof.configuration_sha256() => {}
        _ => return Err(missing("WP-B1 approval digest is not the seed origin's")),
    }
    match not_activated {
        Some(digest)
            if digest != not_activated_route_receipt_digest(proof.seed_receipt_sha256()) =>
        {
            Err(missing(
                "transfer route_receipt_digest is not decision 23(d)'s for the seed receipt",
            ))
        }
        _ => Ok(()),
    }
}

/// Decision 23(d): the route receipt digest of a tenant never activated,
/// the lowercase hex SHA-256 of ASCII `vlite.not-activated/1`, LF, then
/// the seed receipt's 64 lowercase hex SHA-256 (over its exact bytes, LF
/// included), with no trailing LF.
pub(in crate::server::tenant_provisioning) fn not_activated_route_receipt_digest(
    seed_receipt_sha256: &str,
) -> String {
    sha_hex(format!("{NOT_ACTIVATED_PROTOCOL}\n{seed_receipt_sha256}").as_bytes())
}

fn missing(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 packet G: D9 {what}; qualification refused before suffix effects"),
    )
}

#[cfg(test)]
#[path = "wp_b1_tests.rs"]
mod tests;
