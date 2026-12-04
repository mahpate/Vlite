#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, StoreError, is_sha256},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        CampaignBinding, acceptance_key,
    },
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
    let key = acceptance_key(binding).map_err(|_| missing("acceptance key derivation failed"))?;
    let hash = key
        .strip_prefix("dd009-d9/acceptances/")
        .and_then(|tail| tail.strip_suffix(".json"))
        .filter(|hash| is_sha256(hash))
        .ok_or_else(|| missing("acceptance key shape"))?;
    absent(
        evidence,
        &format!("{evidence_prefix}control/v1/revoked/{hash}.json"),
        "acceptance revoked",
    )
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
