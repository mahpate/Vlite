//! DD-009 S3 runtime tests for the opt-in disposable writer: the archive
//! policy budget, the first baseline, cut receipts and quarantine-only
//! collection. Legacy behaviour is covered by the existing tests in
//! `backup_policy.rs`, which this file does not change.
use super::*;
use crate::server::writer_fence::admission::tests::{budget, target};

fn writer_policy(dir: &FilePath, budget: Option<Value>, extra: Value) -> Result<Policy, String> {
    let mut value = json!({"target": target(), "enabled": true, "drill_every": 0,
        "archive": {"enabled": true, "interval_secs": 60}});
    if let Some(budget) = budget {
        value["disposable_writer"] = budget;
    }
    for (key, item) in extra.as_object().unwrap() {
        value[key] = item.clone();
    }
    let file = dir.join("policy.json");
    std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    read_writer_policy(&file).map_err(|error| error.to_string())
}

/// DD-009 S3 (a): both caps are required JSON integers with no default; an
/// explicit zero is a valid budget; anything else refuses at startup.
#[test]
fn disposable_budget_requires_explicit_complete_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (commits, bytes) in [(0, 0), (1, 1), (5, 4096), (u64::MAX, u64::MAX)] {
        let policy = writer_policy(dir, Some(budget(commits, bytes)), json!({})).unwrap();
        assert_eq!(
            serde_json::to_value(&policy).unwrap()["disposable_writer"],
            budget(commits, bytes)
        );
    }
    let refused = |result: Result<Policy, String>, why: &str| {
        let error = result.err().unwrap_or_else(|| panic!("{why}: accepted"));
        assert!(
            error.starts_with("invalid_arguments: archive_policy_invalid: "),
            "{why}: {error}"
        );
    };
    for bad in [
        json!({}),
        json!({"max_unarchived_commits": 5}),
        json!({"max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": "5", "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": 5, "max_unarchived_bytes": 1.5}),
        json!({"max_unarchived_commits": -1, "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": null, "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": 5, "max_unarchived_bytes": 4096, "default": 1}),
        json!(5),
    ] {
        refused(
            writer_policy(dir, Some(bad.clone()), json!({})),
            &bad.to_string(),
        );
    }
    // Beyond u64 range, written as raw JSON text.
    let file = dir.join("policy.json");
    let mut text = serde_json::to_string(&json!({"target": target(), "enabled": true,
        "archive": {"enabled": true}, "disposable_writer": budget(5, 4096)}))
    .unwrap();
    text = text.replace("4096", "18446744073709551616");
    std::fs::write(&file, text).unwrap();
    refused(
        read_writer_policy(&file).map_err(|error| error.to_string()),
        "u64 overflow",
    );
    // A disposable budget needs archiving, and collection is quarantine
    // only (DD-009 decision 2f): retention never deletes its sets.
    for extra in [
        json!({"enabled": false}),
        json!({"archive": {"enabled": false}}),
        json!({"retention_enabled": true}),
    ] {
        refused(
            writer_policy(dir, Some(budget(5, 4096)), extra.clone()),
            &extra.to_string(),
        );
    }
    // Retention stays available to every other writer policy.
    writer_policy(dir, None, json!({"retention_enabled": true})).unwrap();
}
