//! DD-009 E7, packet G's tests. Item 0 pins the frozen D9 wire (decision
//! 35(f)):
//! - it parses and re-encodes to the same JSON value;
//! - every literal is closed;
//! - every object denies unknown fields;
//! - the prerequisites are exactly three.
//!
//! It also pins that the record API and the verifier refuse. Packet G adds
//! the verifier's red-first refusal matrix and its mutants
//! (`dd009-e7-scope.md`). The fixtures are shared with B's tests.

use super::*;
use crate::server::{cloud_backup::fake::Memory, tenant_provisioning::no_reader_sources::C4Stage};
use serde_json::{Value, json};

const DIRECTORY: &str = "00000000-0000-0000-0000-0000000000d1";

fn guid(n: u8) -> String {
    format!("00000000-0000-0000-0000-{n:012}")
}

fn artifact(tag: char) -> Value {
    let digest = tag.to_string().repeat(64);
    json!({
        "name": format!("objects/{digest}"),
        "raw_sha256": digest,
        "byte_length": 1,
        "media_type": "application/json",
        "retention_revision": "0x8DD0000000000001",
    })
}

fn tagged(domain: &str, tag: char) -> Value {
    json!({"algorithm": "sha256", "domain": domain, "value": tag.to_string().repeat(64)})
}

fn store_scope(container: &str, prefix: &str) -> Value {
    json!({
        "resolver_id": "vlite.trusted-store/1",
        "endpoint": "https://vlitetarget.blob.core.windows.net",
        "account": "vlitetarget",
        "container": container,
        "prefix": prefix,
    })
}

fn workload(n: u8, name: &str) -> Value {
    json!({
        "principal": {"directory_id": DIRECTORY, "object_id": guid(n)},
        "client_id": guid(n + 10),
        "resource_id": format!("/subscriptions/00000000-0000-0000-0000-0000000000a1/resourceGroups/vlite-ha-test/providers/Microsoft.ManagedIdentity/userAssignedIdentities/{name}"),
        "incarnation": artifact('9'),
    })
}

/// A complete `vlite.dd009-d9-candidate/1`.
pub(in crate::server) fn candidate() -> Value {
    let commit = "b".repeat(40);
    json!({
        "schema": "vlite.dd009-d9-candidate/1",
        "binding": {
            "domain": "s8-campaign",
            "resource_group_id": "/subscriptions/00000000-0000-0000-0000-0000000000a1/resourceGroups/vlite-ha-test",
            "directory_id": DIRECTORY,
            "subscription_id": "00000000-0000-0000-0000-0000000000a1",
            "run_id": "0123456789ab",
            "scope": {
                "installation_id": "installation",
                "scope_id": "scope",
                "tenant_id": "0".repeat(32),
                "lineage": "0123456789abcdef",
                "authority": store_scope("vlite-coordination", "authority/"),
                "operations": store_scope("vlite-coordination", "control/tenant-operations/"),
            },
            "archive": store_scope("vlite-archive", "authority/"),
            "archive_target_digest": {"protocol": "vlite.archive-target-sha256/1", "value": "a".repeat(64)},
            "candidate_commit": commit,
            "harness_commit": "c".repeat(40),
            "tool_sha256": "d".repeat(64),
            "image_digest": format!("sha256:{}", "e".repeat(64)),
            "binary_sha256": "f".repeat(64),
            "platform": {"os": "linux", "architecture": "x86_64", "filesystem": "ext4"},
            "phase1_plan": artifact('1'),
            "phase2_plan": artifact('2'),
            "principals": {
                "drv": workload(3, "drv"),
                "gw": workload(4, "gw"),
                "run": {"directory_id": DIRECTORY, "object_id": guid(6)},
                "w0": workload(5, "w0"),
            },
        },
        "writer_profile": "disposable-v1",
        "authority_branch": "seeded-absent",
        "archive_target": artifact('6'),
        "archive_target_digest": {"protocol": "vlite.archive-target-sha256/1", "value": "a".repeat(64)},
        "capacity": {"file": artifact('7'), "measurement": artifact('8'), "approved_record": artifact('9')},
        "s7": {
            "repository": "mahpate/Vlite",
            "implementation_commit": commit,
            "workflow_commit": commit,
            "ci_run_id": 1,
            "run_attempt": 1,
            "job_id": 2,
            "job_name": "ha-s7",
            "conclusion": "success",
            "counts": {"expected": 3, "passed": 3, "failed": 0, "ignored": 0},
            "required_cases_sha256": "0".repeat(64),
            "retained_result": artifact('a'),
        },
        "prerequisites": [
            {"kind": "s2-c", "implementation_commit": commit, "protocol": "vlite.s2-c/1", "evidence": {"artifact": artifact('b')}},
            {
                "kind": "s3-b2",
                "implementation_commit": commit,
                "protocol": "vlite.s3-b2/1",
                "evidence": {
                    "artifact": artifact('c'),
                    "semantic_digest": {"protocol": "vlite.s3-b2/1", "value": "1".repeat(64)},
                },
            },
            {"kind": "cr-s4-1", "implementation_commit": commit, "protocol": "vlite.cr-s4-1/1", "evidence": {"artifact": artifact('d')}},
        ],
        "wp_b1": {
            "artifact": artifact('e'),
            "semantic_digest": {"protocol": "vlite.wp-b1-approval/1", "value": "2".repeat(64)},
        },
        "c4": {
            "foundation": artifact('f'),
            "foundation_digest": tagged("vlite.s8-c4-foundation/1", '3'),
            "binding_digest": tagged("vlite.s8-c4-binding/1", '4'),
            "producer_policy_approval": artifact('0'),
        },
        "acceptor_policy": artifact('1'),
        "valid_from_unix_ms": 1_700_000_000_000_u64,
        "expires_unix_ms": 1_700_086_400_000_u64,
    })
}

/// A complete `vlite.dd009-d9-acceptance/1` of [`candidate`].
pub(in crate::server) fn acceptance() -> Value {
    json!({
        "schema": "vlite.dd009-d9-acceptance/1",
        "candidate": candidate(),
        "candidate_digest": tagged("vlite.dd009-d9-candidate/1", '5'),
        "acceptor": {
            "principal": {"directory_id": DIRECTORY, "object_id": guid(3)},
            "authentication_kind": "entra-managed-identity",
            "authorization_policy": artifact('1'),
        },
        "accepted_at_unix_ms": 1_700_000_100_000_u64,
        "verifier_protocol": "vlite.dd009-d9-verifier/1",
        "publication_verification": artifact('2'),
    })
}

fn set(mut value: Value, pointer: &str, to: Value) -> Value {
    *value.pointer_mut(pointer).unwrap() = to;
    value
}

#[test]
fn item0_the_d9_wire_parses_and_re_encodes() {
    let parsed: D9Candidate = serde_json::from_value(candidate()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), candidate());
    let parsed: D9Acceptance = serde_json::from_value(acceptance()).unwrap();
    assert_eq!(serde_json::to_value(&parsed).unwrap(), acceptance());
}

#[test]
fn item0_every_d9_literal_is_closed() {
    for pointer in [
        "/schema",
        "/binding/domain",
        "/binding/scope/authority/resolver_id",
        "/binding/scope/operations/resolver_id",
        "/binding/archive/resolver_id",
        "/binding/archive_target_digest/protocol",
        "/writer_profile",
        "/authority_branch",
        "/archive_target_digest/protocol",
        "/s7/repository",
        "/s7/conclusion",
        "/prerequisites/0/kind",
    ] {
        let changed = set(candidate(), pointer, json!("production"));
        assert!(
            serde_json::from_value::<D9Candidate>(changed).is_err(),
            "{pointer}"
        );
    }
    for pointer in ["/schema", "/verifier_protocol", "/candidate/binding/domain"] {
        let changed = set(acceptance(), pointer, json!("production"));
        assert!(
            serde_json::from_value::<D9Acceptance>(changed).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn item0_the_d9_wire_denies_unknown_fields_and_other_prerequisite_counts() {
    for pointer in [
        "",
        "/binding",
        "/binding/scope",
        "/binding/scope/authority",
        "/binding/archive",
        "/binding/archive_target_digest",
        "/binding/principals/drv",
        "/s7/counts",
        "/prerequisites/1/evidence",
        "/c4/foundation_digest",
    ] {
        let mut changed = candidate();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("enabled".into(), json!(true));
        assert!(
            serde_json::from_value::<D9Candidate>(changed).is_err(),
            "{pointer}"
        );
    }
    for pointer in ["", "/acceptor", "/acceptor/principal"] {
        let mut changed = acceptance();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("enabled".into(), json!(true));
        assert!(
            serde_json::from_value::<D9Acceptance>(changed).is_err(),
            "{pointer}"
        );
    }
    let prerequisites = candidate()["prerequisites"].clone();
    let [first, second, _] = prerequisites.as_array().unwrap().as_slice() else {
        unreachable!()
    };
    for count in [
        json!([first, second]),
        json!([first, second, first, second]),
    ] {
        let changed = set(candidate(), "/prerequisites", count);
        assert!(serde_json::from_value::<D9Candidate>(changed).is_err());
    }
}

/// Item 0 amendment 2: the incarnation and the storage ARM ID have no
/// product source, so a binding that carries either does not parse.
#[test]
fn amendment2_the_binding_has_no_incarnation_or_storage_arm_id() {
    for (pointer, field, value) in [
        ("/binding/scope", "incarnation_id", json!("incarnation")),
        (
            "/binding/archive",
            "account_resource_id",
            json!(
                "/subscriptions/00000000-0000-0000-0000-0000000000a1/resourceGroups/vlite-ha-test/providers/Microsoft.Storage/storageAccounts/vlitetarget"
            ),
        ),
    ] {
        let mut changed = candidate();
        changed
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert(field.into(), value);
        assert!(
            serde_json::from_value::<D9Candidate>(changed).is_err(),
            "{pointer}/{field}"
        );
    }
}

/// A live seam that reads nothing.
struct Unread;

impl LiveBindings for Unread {
    fn runtime(&self) -> Result<Runtime, ApiError> {
        Err(missing("test runtime"))
    }
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError> {
        Err(missing("test capacity"))
    }
    fn artifact(&self, _: &ArtifactRef) -> Result<Vec<u8>, ApiError> {
        Err(missing("test artifact"))
    }
    fn now_unix_ms(&self) -> Result<u64, ApiError> {
        Err(missing("test clock"))
    }
}

#[test]
fn item0_the_record_api_and_the_verifier_refuse() {
    let acceptance: D9Acceptance = serde_json::from_value(acceptance()).unwrap();
    let candidate = &acceptance.candidate;
    let c4 = VerifiedCampaignC4::for_test(
        candidate.c4.foundation_digest.clone(),
        candidate.c4.binding_digest.clone(),
        serde_json::from_value(tagged("vlite.s8-c4-live/1", '6')).unwrap(),
        candidate.wp_b1.artifact.clone(),
        C4Stage::SeedPreflight {
            seed_intent: candidate.archive_target.clone(),
            seed_receipt: candidate.archive_target.clone(),
        },
    );
    let acceptor = AuthenticatedAcceptor {
        principal: acceptance.acceptor.principal.clone(),
        authentication_kind: acceptance.acceptor.authentication_kind.clone(),
    };
    let store = Memory::default();
    let refused = |result: Result<(), ApiError>| matches!(result, Err(error) if error.code == "qualification_missing");
    assert!(refused(acceptance_key(&candidate.binding).map(drop)));
    assert!(refused(
        publish_acceptance(&store, "ops", candidate, &acceptor, &c4, &Unread).map(drop)
    ));
    assert!(refused(
        read_acceptance(&store, "ops", &candidate.binding).map(drop)
    ));
    let invocation = Invocation {
        binding: &candidate.binding,
    };
    assert!(refused(
        verify(&acceptance, &invocation, &c4, &Unread).map(drop)
    ));
}
