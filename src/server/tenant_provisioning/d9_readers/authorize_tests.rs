#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use super::*;
use crate::server::{
    cloud_backup::sha_hex,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        Principal, tests::candidate,
    },
};
use axum::http::StatusCode;
use serde_json::json;

fn fixture() -> (Vec<u8>, D9Candidate, AuthenticatedAcceptor) {
    let mut candidate: D9Candidate = serde_json::from_value(candidate()).unwrap();
    candidate.binding.resource_group_id =
        "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126"
            .into();
    candidate.binding.principals.run.object_id = "ABCDEF00-0000-0000-0000-000000000000".into();
    let acceptor = AuthenticatedAcceptor {
        principal: candidate.binding.principals.drv.principal.clone(),
        authentication_kind: "entra-managed-identity".into(),
    };
    let mut policy: serde_json::Value =
        serde_json::from_slice(include_bytes!("s8-acceptor-policy.json")).unwrap();
    policy["status"] = json!("approved");
    policy["run_actor"]["directory_id"] = json!(candidate.binding.principals.run.directory_id);
    policy["run_actor"]["object_id_sha256"] = json!(sha_hex(
        candidate
            .binding
            .principals
            .run
            .object_id
            .to_ascii_lowercase()
            .as_bytes()
    ));
    (serde_json::to_vec(&policy).unwrap(), candidate, acceptor)
}

fn refused(result: Result<AcceptorPolicy, ApiError>, check: &str) {
    let error = result.unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert!(error.message.starts_with("DD-009 D9 v1 "));
    assert!(error.message.contains(check), "{}", error.message);
}

// An explicit canonical fixture: the committed policy with the given status, whatever the committed status is.
fn policy_with_status(status: &str) -> Vec<u8> {
    let mut policy: serde_json::Value =
        serde_json::from_slice(include_bytes!("s8-acceptor-policy.json")).unwrap();
    policy["status"] = json!(status);
    serde_json::to_vec(&policy).unwrap()
}

#[test]
fn approved_exact_policies_authorize() {
    let (policy, candidate, acceptor) = fixture();
    assert!(
        authorize(
            &policy,
            b"producer",
            &policy,
            b"producer",
            &candidate,
            &acceptor
        )
        .is_ok()
    );
}

#[test]
fn committed_draft_refuses_before_other_checks() {
    let (_, candidate, acceptor) = fixture();
    let draft = policy_with_status("draft");
    assert_eq!(
        parse_acceptor_policy(&draft).unwrap().status,
        PolicyStatus::Draft
    );
    // Every later check would refuse too: neither retained policy is the compiled one, and the compiled producer
    // policy is empty.
    refused(
        authorize(
            &draft,
            b"",
            b"different",
            b"different",
            &candidate,
            &acceptor,
        ),
        "acceptor policy is a draft",
    );
    // Approved, the same bytes refuse at the next check, so the draft refusal came first.
    refused(
        authorize(
            &policy_with_status("approved"),
            b"",
            b"different",
            b"different",
            &candidate,
            &acceptor,
        ),
        "retained acceptor policy differs from compiled bytes",
    );
}

/// The committed bytes parse, and G holds them to their own status: a draft
/// refuses at the draft check, and an approved policy passes it and refuses
/// the fixture candidate at a later check.
#[test]
fn committed_policy_is_held_to_its_status() {
    let (_, candidate, acceptor) = fixture();
    let policy = include_bytes!("s8-acceptor-policy.json");
    let status = parse_acceptor_policy(policy).unwrap().status;
    let result = authorize(
        policy,
        b"producer",
        policy,
        b"producer",
        &candidate,
        &acceptor,
    );
    if status == PolicyStatus::Approved {
        let error = result.unwrap_err();
        assert!(
            !error.message.contains("acceptor policy is a draft"),
            "{}",
            error.message
        );
    } else {
        refused(result, "acceptor policy is a draft");
    }
}

#[test]
fn both_retained_policies_must_match_and_producer_must_exist() {
    let (policy, candidate, acceptor) = fixture();
    refused(
        authorize(
            &policy,
            b"producer",
            b"different",
            b"producer",
            &candidate,
            &acceptor,
        ),
        "retained acceptor policy",
    );
    refused(
        authorize(
            &policy,
            b"producer",
            &policy,
            b"different",
            &candidate,
            &acceptor,
        ),
        "retained producer policy",
    );
    refused(
        authorize(&policy, b"", &policy, b"", &candidate, &acceptor),
        "producer policy is empty",
    );
    refused(
        authorize(
            b"{}",
            b"producer",
            b"{}",
            b"producer",
            &candidate,
            &acceptor,
        ),
        "policy",
    );
}

#[test]
fn policy_and_candidate_scope_and_run_actor_must_match() {
    let (policy, candidate, acceptor) = fixture();
    for (pointer, replacement, check) in [
        (
            "/resource_group_id",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups/other".to_owned(),
            "resource group",
        ),
        (
            "/run_actor/directory_id",
            "00000000-0000-0000-0000-000000000000".into(),
            "run actor directory",
        ),
        (
            "/run_actor/object_id_sha256",
            "0".repeat(64),
            "run actor object",
        ),
    ] {
        let mut changed: serde_json::Value = serde_json::from_slice(&policy).unwrap();
        *changed.pointer_mut(pointer).unwrap() = json!(replacement);
        let changed = serde_json::to_vec(&changed).unwrap();
        refused(
            authorize(
                &changed,
                b"producer",
                &changed,
                b"producer",
                &candidate,
                &acceptor,
            ),
            check,
        );
    }
}

#[test]
fn actual_acceptor_must_be_drv_with_managed_authentication() {
    let (policy, candidate, acceptor) = fixture();
    for (principal, kind) in [
        (acceptor.principal.clone(), "shared-key"),
        (
            Principal {
                directory_id: "different".into(),
                ..acceptor.principal.clone()
            },
            "entra-managed-identity",
        ),
        (
            Principal {
                object_id: "different".into(),
                ..acceptor.principal.clone()
            },
            "entra-managed-identity",
        ),
    ] {
        let acceptor = AuthenticatedAcceptor {
            principal,
            authentication_kind: kind.into(),
        };
        refused(
            authorize(
                &policy,
                b"producer",
                &policy,
                b"producer",
                &candidate,
                &acceptor,
            ),
            "acceptor",
        );
    }
}

#[test]
fn claims_match_all_three_drv_identifiers_case_insensitively() {
    let (_, mut candidate, _) = fixture();
    let drv = &mut candidate.binding.principals.drv;
    drv.principal.directory_id = "abcdef00-0000-0000-0000-000000000000".into();
    drv.principal.object_id = "abcdef00-0000-0000-0000-000000000001".into();
    drv.client_id = "abcdef00-0000-0000-0000-000000000002".into();
    let claims = || ManagedIdentityClaims {
        directory_id: candidate
            .binding
            .principals
            .drv
            .principal
            .directory_id
            .to_ascii_uppercase(),
        object_id: candidate
            .binding
            .principals
            .drv
            .principal
            .object_id
            .to_ascii_uppercase(),
        client_id: candidate
            .binding
            .principals
            .drv
            .client_id
            .to_ascii_uppercase(),
    };
    let accepted = acceptor_from_claims(&claims(), &candidate.binding).unwrap();
    assert_eq!(
        accepted.principal,
        candidate.binding.principals.drv.principal
    );
    assert_eq!(accepted.authentication_kind, "entra-managed-identity");
    for field in 0..3 {
        let mut claims = claims();
        match field {
            0 => claims.directory_id = "sensitive-wrong-directory".into(),
            1 => claims.object_id = "sensitive-wrong-object".into(),
            _ => claims.client_id = "sensitive-wrong-client".into(),
        }
        let error = acceptor_from_claims(&claims, &candidate.binding).unwrap_err();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "qualification_missing");
        assert!(
            error
                .message
                .starts_with("DD-009 D9 v1 acceptor_from_claims: ")
        );
        assert!(!error.message.contains("sensitive-wrong"));
    }
}
