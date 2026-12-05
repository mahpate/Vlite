use super::provenance::revocation_marker;
use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::CampaignBinding,
};

pub(in crate::server) fn check_controls(
    evidence: &dyn ObjectStore,
    evidence_prefix: &str,
    binding: &CampaignBinding,
) -> Result<(), ApiError> {
    check_prefix(evidence_prefix)?;
    absent(
        evidence,
        &format!("{evidence_prefix}control/v1/campaign-ended.json"),
        "campaign ended",
    )?;
    check_not_revoked(evidence, evidence_prefix, binding)
}

pub(in crate::server) fn check_not_revoked(
    evidence: &dyn ObjectStore,
    evidence_prefix: &str,
    binding: &CampaignBinding,
) -> Result<(), ApiError> {
    check_prefix(evidence_prefix)?;
    // W5's one derivation of the marker's name (P4's integration note 1).
    let marker = revocation_marker(evidence_prefix, binding)
        .map_err(|_| missing("acceptance key derivation failed"))?;
    absent(evidence, &marker, "acceptance revoked")
}

fn check_prefix(prefix: &str) -> Result<(), ApiError> {
    if !prefix.is_empty() && !prefix.ends_with('/') {
        return Err(missing("evidence prefix must be empty or end with /"));
    }
    Ok(())
}

fn absent(evidence: &dyn ObjectStore, name: &str, present: &str) -> Result<(), ApiError> {
    match evidence.get(name, 4096) {
        Err(StoreError::NotFound) => Ok(()),
        Ok(_) => Err(missing(present)),
        Err(_) => Err(missing("control marker unreadable")),
    }
}

fn missing(check: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 controls: {check}"),
    )
}

#[cfg(test)]
#[path = "controls_tests.rs"]
mod tests;
