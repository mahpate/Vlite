#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use super::*;
use axum::http::StatusCode;
use serde_json::{Value, json};

fn fixture() -> Value {
    serde_json::from_slice(include_bytes!("s8-acceptor-policy.json")).unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

// An explicit fixture: the committed policy with the given status, whatever the committed status is.
fn with_status(status: &str) -> Value {
    let mut value = fixture();
    value["status"] = json!(status);
    value
}

fn refused(bytes: &[u8]) {
    let error = parse_acceptor_policy(bytes).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert!(error.message.starts_with("DD-009 D9 v1 policy: "));
}

#[test]
fn draft_fixture_is_canonical_and_parseable() {
    // The committed bytes are canonical and parse, whatever their status.
    let raw = include_bytes!("s8-acceptor-policy.json");
    assert_eq!(bytes(&fixture()), raw);
    parse_acceptor_policy(raw).unwrap();
    for (status, expected) in [
        ("draft", PolicyStatus::Draft),
        ("approved", PolicyStatus::Approved),
    ] {
        assert_eq!(
            parse_acceptor_policy(&bytes(&with_status(status)))
                .unwrap()
                .status,
            expected
        );
    }
}

#[test]
fn noncanonical_encodings_refuse() {
    // Each mutation must change the bytes it starts from, so none passes as a no-op. The framing and key-order
    // mutations start from the committed bytes, whatever their status, and from an explicit draft; the status
    // member's start from the explicit draft.
    fn changed(original: &[u8], mutated: Vec<u8>) -> Vec<u8> {
        assert_ne!(mutated, original, "the mutation left the bytes unchanged");
        mutated
    }
    let draft = bytes(&with_status("draft"));
    for raw in [
        include_bytes!("s8-acceptor-policy.json").as_slice(),
        draft.as_slice(),
    ] {
        parse_acceptor_policy(raw).unwrap();
        refused(&changed(raw, [b" ".as_slice(), raw].concat()));
        refused(&changed(raw, [raw, b"\n".as_slice()].concat()));
        refused(&changed(raw, [b"\xef\xbb\xbf".as_slice(), raw].concat()));
        let text = std::str::from_utf8(raw).unwrap();
        refused(&changed(
            raw,
            text.replacen(
                "\"authentication_kind\":\"entra-managed-identity\",\"verb\":\"tenant-deployment d9-accept\"",
                "\"verb\":\"tenant-deployment d9-accept\",\"authentication_kind\":\"entra-managed-identity\"",
                1,
            )
            .into_bytes(),
        ));
    }
    let text = std::str::from_utf8(&draft).unwrap();
    refused(&changed(
        &draft,
        text.replacen("\"status\":\"draft\"", "\"status\" : \"draft\"", 1)
            .into_bytes(),
    ));
    refused(&changed(
        &draft,
        text.replacen("draft", "\\u0064raft", 1).into_bytes(),
    ));
}

#[test]
fn every_object_denies_unknown_and_duplicate_keys() {
    for pointer in [
        "",
        "/run_actor",
        "/acceptor",
        "/capacity",
        "/s7",
        "/s7/required_cases/0",
        "/capabilities/0",
        "/capabilities/1",
        "/capabilities/2",
        "/capabilities/0/required_cases/0",
        "/controls",
        "/locators",
    ] {
        let mut value = fixture();
        let object = value.pointer_mut(pointer).unwrap().as_object_mut().unwrap();
        object.insert("unexpected".into(), json!("value"));
        refused(&bytes(&value));

        let mut value = fixture();
        let object = value.pointer_mut(pointer).unwrap().as_object_mut().unwrap();
        let (key, entry) = object.iter().next().unwrap();
        let pair = format!("{}:{}", serde_json::to_string(key).unwrap(), entry);
        let original = serde_json::to_string(object).unwrap();
        let duplicate = original.replacen('{', &format!("{{{pair},"), 1);
        let text = String::from_utf8(bytes(&value)).unwrap();
        let text = text.replacen(&original, &duplicate, 1);
        assert!(serde_json::from_slice::<AcceptorPolicy>(text.as_bytes()).is_err());
        refused(text.as_bytes());
    }
}

#[test]
fn literals_and_capability_order_are_closed() {
    for pointer in [
        "/schema",
        "/status",
        "/domain",
        "/repository",
        "/acceptor/verb",
        "/acceptor/authentication_kind",
        "/acceptor/workload",
        "/controls/campaign_ended",
        "/controls/revoked_prefix",
        "/locators/request_prefix",
        "/locators/image_receipt",
        "/capabilities/0/kind",
    ] {
        let mut value = fixture();
        *value.pointer_mut(pointer).unwrap() = json!("wrong");
        refused(&bytes(&value));
    }
    for kinds in [
        vec!["s3-b2", "s2-c", "cr-s4-1"],
        vec!["s2-c", "s2-c", "cr-s4-1"],
        vec!["s2-c", "s3-b2", "s3-b2"],
    ] {
        let mut value = fixture();
        for (i, kind) in kinds.iter().enumerate() {
            value["capabilities"][i]["kind"] = json!(kind);
        }
        refused(&bytes(&value));
    }
    for count in [0, 2, 4] {
        let mut value = fixture();
        let capability = value["capabilities"][0].clone();
        value["capabilities"] = json!(vec![capability; count]);
        refused(&bytes(&value));
    }
}

#[test]
fn identity_and_resource_group_formats_refuse() {
    for (pointer, invalid) in [
        (
            "/run_actor/directory_id",
            "00000000-0000-0000-0000-00000000000A".to_owned(),
        ),
        ("/run_actor/directory_id", "not-a-uuid".into()),
        ("/run_actor/object_id_sha256", "A".repeat(64)),
        ("/run_actor/object_id_sha256", "a".repeat(63)),
        (
            "/resource_group_id",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/test".into(),
        ),
        (
            "/resource_group_id",
            "/subscriptions/00000000-0000-0000-0000-00000000000A/resourcegroups/test".into(),
        ),
        (
            "/resource_group_id",
            "/subscriptions/no/resourcegroups/test".into(),
        ),
        (
            "/resource_group_id",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups/".into(),
        ),
        (
            "/resource_group_id",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourcegroups/not/allowed".into(),
        ),
    ] {
        let mut value = fixture();
        *value.pointer_mut(pointer).unwrap() = json!(invalid);
        refused(&bytes(&value));
    }
}

#[test]
fn capacity_records_are_nonempty_hashes_in_strict_order() {
    for records in [
        json!([]),
        json!(["x"]),
        json!(["A".repeat(64)]),
        json!(["b".repeat(64), "a".repeat(64)]),
        json!(["a".repeat(64), "a".repeat(64)]),
    ] {
        let mut value = fixture();
        value["capacity"]["approved_records"] = records;
        refused(&bytes(&value));
    }
    let mut value = fixture();
    value["capacity"]["approved_records"] = json!(["a".repeat(64), "b".repeat(64)]);
    assert!(parse_acceptor_policy(&bytes(&value)).is_ok());
}

#[test]
fn all_jobs_and_required_cases_are_nonempty_and_strictly_ordered() {
    for section in [
        "/s7",
        "/capabilities/0",
        "/capabilities/1",
        "/capabilities/2",
    ] {
        for (field, invalid) in [
            ("job_name", json!("")),
            ("required_cases", json!([])),
            ("required_cases", json!([{"target":"","case":"x"}])),
            ("required_cases", json!([{"target":"lib","case":""}])),
            (
                "required_cases",
                json!([{"target":"lib","case":"b"},{"target":"lib","case":"a"}]),
            ),
            (
                "required_cases",
                json!([{"target":"z","case":"a"},{"target":"a","case":"z"}]),
            ),
            (
                "required_cases",
                json!([{"target":"lib","case":"a"},{"target":"lib","case":"a"}]),
            ),
        ] {
            let mut value = fixture();
            value.pointer_mut(section).unwrap()[field] = invalid;
            refused(&bytes(&value));
        }
        let mut value = fixture();
        value.pointer_mut(section).unwrap()["required_cases"] =
            json!([{"target":"a","case":"z"},{"target":"b","case":"a"}]);
        assert!(parse_acceptor_policy(&bytes(&value)).is_ok());
    }
    for workflow in ["", "ci.yml", ".github/workflows-other/ci.yml"] {
        let mut value = fixture();
        value["s7"]["workflow_path"] = json!(workflow);
        refused(&bytes(&value));
    }
    for i in 0..3 {
        for (field, invalid) in [("protocol", json!("")), ("residuals", json!([""]))] {
            let mut value = fixture();
            value["capabilities"][i][field] = invalid;
            refused(&bytes(&value));
        }
    }
}

#[test]
fn restricted_profile_and_size_bounds_refuse() {
    for invalid in [
        json!("\u{e9}"),
        json!("\n"),
        json!("\u{7f}"),
        json!("a".repeat(4097)),
        json!(true),
        json!(null),
        json!(1.5),
        json!(9_007_199_254_740_992_u64),
    ] {
        let mut value = fixture();
        value["s7"]["job_name"] = invalid;
        refused(&bytes(&value));
    }
    refused(&vec![b' '; 65_537]);
    let mut value = fixture();
    value["capabilities"][0]["residuals"] = json!(vec!["a".repeat(4096); 16]);
    refused(&bytes(&value));
    let mut value = fixture();
    value["s7"]["job_name"] = json!("a".repeat(4096));
    assert!(parse_acceptor_policy(&bytes(&value)).is_ok());
    refused(b"not json");
}
