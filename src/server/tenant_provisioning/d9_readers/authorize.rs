#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use super::policy::{AcceptorPolicy, PolicyStatus, parse_acceptor_policy};
use crate::server::{
    ApiError,
    cloud_backup::{azure::ManagedIdentityClaims, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        AuthenticatedAcceptor, CampaignBinding, D9Candidate,
    },
};

pub(in crate::server) fn authorize(
    compiled_acceptor_policy: &[u8],
    compiled_producer_policy: &[u8],
    retained_acceptor_policy: &[u8],
    retained_producer_policy: &[u8],
    candidate: &D9Candidate,
    acceptor: &AuthenticatedAcceptor,
) -> Result<AcceptorPolicy, ApiError> {
    let policy = parse_acceptor_policy(compiled_acceptor_policy)?;
    if policy.status != PolicyStatus::Approved {
        return Err(missing("acceptor policy is a draft"));
    }
    if retained_acceptor_policy != compiled_acceptor_policy {
        return Err(missing(
            "retained acceptor policy differs from compiled bytes",
        ));
    }
    if retained_producer_policy != compiled_producer_policy {
        return Err(missing(
            "retained producer policy differs from compiled bytes",
        ));
    }
    if compiled_producer_policy.is_empty() {
        return Err(missing("producer policy is empty"));
    }
    let binding = &candidate.binding;
    let domain = serde_json::to_value(binding.domain).map_err(|_| missing("domain encoding"))?;
    if domain.as_str() != Some(policy.domain.as_str()) {
        return Err(missing("campaign domain mismatch"));
    }
    if policy.resource_group_id != binding.resource_group_id {
        return Err(missing("campaign resource group mismatch"));
    }
    let repository = serde_json::to_value(candidate.s7.repository)
        .map_err(|_| missing("repository encoding"))?;
    if repository.as_str() != Some(policy.repository.as_str()) {
        return Err(missing("S7 repository mismatch"));
    }
    if policy.run_actor.directory_id != binding.principals.run.directory_id {
        return Err(missing("run actor directory mismatch"));
    }
    if policy.run_actor.object_id_sha256
        != sha_hex(
            binding
                .principals
                .run
                .object_id
                .to_ascii_lowercase()
                .as_bytes(),
        )
    {
        return Err(missing("run actor object ID hash mismatch"));
    }
    if acceptor.authentication_kind != policy.acceptor.authentication_kind {
        return Err(missing("acceptor authentication kind mismatch"));
    }
    if acceptor.principal != binding.principals.drv.principal {
        return Err(missing("acceptor principal is not drv"));
    }
    Ok(policy)
}

pub(in crate::server) fn acceptor_from_claims(
    claims: &ManagedIdentityClaims,
    binding: &CampaignBinding,
) -> Result<AuthenticatedAcceptor, ApiError> {
    let drv = &binding.principals.drv;
    for (actual, expected, check) in [
        (
            &claims.directory_id,
            &drv.principal.directory_id,
            "directory ID mismatch",
        ),
        (
            &claims.object_id,
            &drv.principal.object_id,
            "object ID mismatch",
        ),
        (&claims.client_id, &drv.client_id, "client ID mismatch"),
    ] {
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "qualification_missing",
                format!("DD-009 D9 v1 acceptor_from_claims: {check}"),
            ));
        }
    }
    Ok(AuthenticatedAcceptor {
        principal: drv.principal.clone(),
        authentication_kind: "entra-managed-identity".into(),
    })
}

fn missing(check: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 authorize: {check}"),
    )
}

#[cfg(test)]
#[path = "authorize_tests.rs"]
mod tests;
