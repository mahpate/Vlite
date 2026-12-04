#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use super::*;
use crate::server::{
    cloud_backup::{Blob, Cond, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        acceptance_key, tests::candidate,
    },
};
use axum::http::StatusCode;
use std::{collections::VecDeque, io::Write, path::Path, sync::Mutex};

struct Reads {
    expected: Mutex<VecDeque<(String, Result<Blob, StoreError>)>>,
}

impl Reads {
    fn new(expected: Vec<(String, Result<Blob, StoreError>)>) -> Self {
        Self {
            expected: Mutex::new(expected.into()),
        }
    }

    fn drained(&self) {
        assert!(self.expected.lock().unwrap().is_empty());
    }
}

impl ObjectStore for Reads {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        assert_eq!(max, 4096);
        let (expected, result) = self
            .expected
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected GET");
        assert_eq!(name, expected);
        result
    }
    fn download(&self, _: &str, _: &mut dyn Write, _: u64) -> Result<u64, StoreError> {
        panic!("unexpected download")
    }
    fn put(&self, _: &str, _: &[u8], _: Cond<'_>) -> Result<String, StoreError> {
        panic!("unexpected put")
    }
    fn put_file(&self, _: &str, _: &Path, _: Cond<'_>) -> Result<String, StoreError> {
        panic!("unexpected put_file")
    }
    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("unexpected delete")
    }
    fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
        panic!("unexpected list")
    }
}

fn binding() -> CampaignBinding {
    let mut value = candidate()["binding"].clone();
    let rg =
        "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";
    value["resource_group_id"] = serde_json::json!(rg);
    value["subscription_id"] = serde_json::json!("82506e98-9fdb-41f5-ab67-031005041a26");
    for name in ["drv", "gw", "w0"] {
        value["principals"][name]["resource_id"] = serde_json::json!(format!(
            "{rg}/providers/microsoft.managedidentity/userassignedidentities/{name}"
        ));
    }
    serde_json::from_value(value).unwrap()
}

fn revoked(prefix: &str, binding: &CampaignBinding) -> String {
    let key = acceptance_key(binding).unwrap();
    let hash = key
        .strip_prefix("dd009-d9/acceptances/")
        .unwrap()
        .strip_suffix(".json")
        .unwrap();
    format!("{prefix}control/v1/revoked/{hash}.json")
}

fn refused(result: Result<(), ApiError>, check: &str) {
    let error = result.unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert!(error.message.starts_with("DD-009 D9 v1 controls: "));
    assert!(error.message.contains(check), "{}", error.message);
    assert!(!error.message.contains("sensitive"));
}

#[test]
fn absent_markers_pass_in_order_with_exact_names_and_bounds() {
    let binding = binding();
    for prefix in ["", "campaign/evidence/"] {
        let reads = Reads::new(vec![
            (
                format!("{prefix}control/v1/campaign-ended.json"),
                Err(StoreError::NotFound),
            ),
            (revoked(prefix, &binding), Err(StoreError::NotFound)),
        ]);
        assert!(check_controls(&reads, prefix, &binding).is_ok());
        reads.drained();
        let reads = Reads::new(vec![(revoked(prefix, &binding), Err(StoreError::NotFound))]);
        assert!(check_not_revoked(&reads, prefix, &binding).is_ok());
        reads.drained();
    }
}

#[test]
fn marker_presence_and_all_non_not_found_errors_refuse() {
    let binding = binding();
    for revocation in [false, true] {
        for outcome in 0..5 {
            let result = match outcome {
                0 => Ok(Blob {
                    bytes: vec![],
                    etag: "revision".into(),
                }),
                1 => Err(StoreError::Unknown("sensitive transport".into())),
                2 => Err(StoreError::Failed("sensitive failure".into())),
                3 => Err(StoreError::TooLarge),
                _ => Err(StoreError::Conflict),
            };
            let marker = if revocation {
                revoked("e/", &binding)
            } else {
                "e/control/v1/campaign-ended.json".into()
            };
            let mut expected = vec![];
            if revocation {
                expected.push((
                    "e/control/v1/campaign-ended.json".into(),
                    Err(StoreError::NotFound),
                ));
            }
            expected.push((marker, result));
            let reads = Reads::new(expected);
            let check = if outcome != 0 {
                "control marker unreadable"
            } else if revocation {
                "acceptance revoked"
            } else {
                "campaign ended"
            };
            refused(check_controls(&reads, "e/", &binding), check);
            reads.drained();
        }
    }
}

#[test]
fn revocation_only_reader_also_fails_closed() {
    let binding = binding();
    for result in [
        Ok(Blob {
            bytes: b"not-json".to_vec(),
            etag: String::new(),
        }),
        Err(StoreError::Unknown("sensitive".into())),
        Err(StoreError::Failed("sensitive".into())),
    ] {
        let reads = Reads::new(vec![(revoked("", &binding), result)]);
        assert!(check_not_revoked(&reads, "", &binding).is_err());
        reads.drained();
    }
}

#[test]
fn invalid_prefix_or_binding_refuses_without_effects() {
    let reads = Reads::new(vec![]);
    let binding = binding();
    refused(
        check_controls(&reads, "missing-slash", &binding),
        "evidence prefix",
    );
    refused(
        check_not_revoked(&reads, "missing-slash", &binding),
        "evidence prefix",
    );
    let mut invalid = binding;
    invalid.run_id = "bad".into();
    refused(check_not_revoked(&reads, "", &invalid), "acceptance key");
    reads.drained();
}
