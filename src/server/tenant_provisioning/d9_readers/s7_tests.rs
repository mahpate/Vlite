use super::*;
use axum::http::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, collections::BTreeMap};

const REQUIRED: &[(&str, &str)] = &[
    ("ha_target", "alpha::one"),
    ("ha_target", "beta"),
    ("lib", "gamma::three"),
];
const PREFIX: &str = "2026-12-04T12:34:56.1234567Z ";

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn artifact(bytes: &[u8]) -> ArtifactRef {
    let sha = digest(bytes);
    ArtifactRef {
        name: format!("objects/{sha}"),
        raw_sha256: sha,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision: "etag-1".into(),
    }
}

fn expectation() -> S7Expectation<'static> {
    S7Expectation {
        repository: "mahpate/Vlite",
        workflow_path: ".github/workflows/ci.yml",
        job_name: "ha-azurite",
        required: REQUIRED,
    }
}

fn required_digest() -> String {
    let cases: Vec<_> = REQUIRED
        .iter()
        .map(|(target, case)| json!({"case": case, "target": target}))
        .collect();
    digest(&serde_json::to_vec(&cases).unwrap())
}

struct Fixture {
    binding: CampaignBinding,
    s7: S7Evidence,
    w2: Value,
    run: Value,
    job: Value,
    log: String,
}

impl Fixture {
    fn new() -> Self {
        use crate::server::failover::operations::phase_two::lifecycle::suffix::qualification;
        let binding: CampaignBinding =
            serde_json::from_value(qualification::tests::candidate()["binding"].clone()).unwrap();
        let head = binding.candidate_commit.clone();
        let counts = json!({"expected": 3, "passed": 3, "failed": 0, "ignored": 0});
        let s7: S7Evidence = serde_json::from_value(json!({
            "repository": "mahpate/Vlite", "implementation_commit": head,
            "workflow_commit": "b".repeat(40), "ci_run_id": 123, "run_attempt": 2,
            "job_id": 456, "job_name": "ha-azurite", "conclusion": "success",
            "counts": counts, "required_cases_sha256": required_digest(),
            "retained_result": artifact(b"placeholder"),
        }))
        .unwrap();
        let run = json!({
            "id": 123, "run_attempt": 2, "head_sha": head, "conclusion": "success",
            "event": "workflow_dispatch",
            "path": ".github/workflows/ci.yml", "repository": {"full_name": "mahpate/Vlite"},
            "github_extra_field": true,
        });
        let job = json!({
            "id": 456, "run_id": 123, "run_attempt": 2, "head_sha": head,
            "name": "ha-azurite", "conclusion": "success",
        });
        let lines = [
            "##[group]ha_target",
            "running 2 tests",
            "test alpha::one has been running for over 60 seconds",
            "test alpha::one ... ok",
            "test beta ... ok",
            "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s",
            "tested-executable ha_target sha256=dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            "##[endgroup]",
            "##[group]lib (1 named tests)",
            "test gamma::three ... ok",
            "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s",
            "tested-executable lib sha256=eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            "##[endgroup]",
        ];
        let log = lines
            .iter()
            .map(|line| format!("{PREFIX}{line}\n"))
            .collect();
        let w2 = json!({
            "schema": "vlite.s8-s7-result/1", "repository": "mahpate/Vlite",
            "head_sha": head,
            "workflow": {"path": ".github/workflows/ci.yml", "commit": "b".repeat(40), "blob_oid": "c".repeat(40)},
            "run": {"id": 123, "attempt": 2, "conclusion": "success"},
            "job": {"id": 456, "name": "ha-azurite", "conclusion": "success"},
            "sources": {"run": artifact(b""), "job": artifact(b""), "log": artifact(b"")},
            "cases": REQUIRED.iter().map(|(target, case)| json!({"target": target, "case": case, "outcome": "ok"})).collect::<Vec<_>>(),
            "counts": counts,
            "tested_executables": [
                {"target": "ha_target", "sha256": "d".repeat(64)},
                {"target": "lib", "sha256": "e".repeat(64)},
            ],
            "captured_unix_ms": 1796400000000u64,
        });
        Self {
            binding,
            s7,
            w2,
            run,
            job,
            log,
        }
    }

    fn retained(&mut self) -> BTreeMap<String, Vec<u8>> {
        let mut objects = BTreeMap::new();
        for (name, bytes) in [
            ("run", serde_json::to_vec(&self.run).unwrap()),
            ("job", serde_json::to_vec(&self.job).unwrap()),
            ("log", self.log.as_bytes().to_vec()),
        ] {
            let mut reference = artifact(&bytes);
            if name == "log" {
                reference.media_type = "text/plain".into();
            }
            self.w2["sources"][name] = serde_json::to_value(&reference).unwrap();
            objects.insert(reference.name, bytes);
        }
        let bytes = serde_json::to_vec(&self.w2).unwrap();
        self.s7.retained_result = artifact(&bytes);
        objects.insert(self.s7.retained_result.name.clone(), bytes);
        objects
    }

    fn check(&mut self) -> Result<(), ApiError> {
        let objects = self.retained();
        verify_s7_result(&self.binding, &self.s7, &expectation(), &|r, max| {
            read_object(&objects, r, max)
        })
    }

    fn replace_executable(&mut self, target: &str, replacement: &str) {
        let exe = self.w2["tested_executables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|exe| exe["target"] == target)
            .unwrap();
        let line = format!(
            "tested-executable {target} sha256={}",
            exe["sha256"].as_str().unwrap()
        );
        assert!(self.log.contains(&line));
        self.log = self.log.replace(&line, replacement);
    }
}

fn read_object(
    objects: &BTreeMap<String, Vec<u8>>,
    r: &ArtifactRef,
    max: u64,
) -> Result<Vec<u8>, ApiError> {
    let bytes = objects
        .get(&r.name)
        .ok_or_else(|| refusal("missing object"))?;
    if r.name != format!("objects/{}", r.raw_sha256)
        || r.retention_revision != "etag-1"
        || bytes.len() as u64 != r.byte_length
        || bytes.len() as u64 > max
        || digest(bytes) != r.raw_sha256
    {
        return Err(refusal("invalid retained object"));
    }
    Ok(bytes.clone())
}

fn refusal(check: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 verify_s7: {check}"),
    )
}

fn refused(result: Result<(), ApiError>) {
    let error = result.expect_err("must refuse");
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert!(error.message.starts_with("DD-009 D9 v1 verify_s7: "));
}

#[test]
fn valid_sources_and_exact_read_bounds() {
    let mut f = Fixture::new();
    let objects = f.retained();
    let bounds = RefCell::new(Vec::new());
    verify_s7_result(&f.binding, &f.s7, &expectation(), &|r, max| {
        bounds.borrow_mut().push(max);
        read_object(&objects, r, max)
    })
    .unwrap();
    assert_eq!(
        *bounds.borrow(),
        [1_048_576, 1_048_576, 1_048_576, 67_108_864]
    );
}

#[test]
fn required_hash_matches_jcs() {
    assert_eq!(required_cases_sha256(REQUIRED).unwrap(), required_digest());
}

#[test]
fn required_hash_rejects_empty_unsorted_duplicate_and_non_profile_strings() {
    let long = "x".repeat(4097);
    for cases in [
        vec![],
        vec![("lib", "z"), ("ha_target", "a")],
        vec![("lib", "b"), ("lib", "a")],
        vec![("lib", "a"), ("lib", "a")],
        vec![("", "a")],
        vec![("lib", "")],
        vec![("lib", "a\n")],
        vec![("lib", "\u{7f}")],
        vec![("lib", "\u{e9}")],
        vec![(long.as_str(), "a")],
        vec![("lib", long.as_str())],
    ] {
        assert!(required_cases_sha256(&cases).is_err(), "{cases:?}");
    }
    assert!(required_cases_sha256(&[("lib", &"x".repeat(4096))]).is_ok());
}

#[test]
fn candidate_commit_is_bound_even_when_all_captures_agree() {
    let mut f = Fixture::new();
    f.binding.candidate_commit = "f".repeat(40);
    refused(f.check());
}

#[test]
fn w2_identity_matrix() {
    for (pointer, value) in [
        ("/schema", json!("vlite.s8-s7-result/2")),
        ("/repository", json!("other/repo")),
        ("/head_sha", json!("f".repeat(40))),
        ("/workflow/path", json!(".github/workflows/other.yml")),
        ("/workflow/commit", json!("f".repeat(40))),
        ("/run/id", json!(124)),
        ("/run/attempt", json!(3)),
        ("/run/conclusion", json!("failure")),
        ("/job/id", json!(457)),
        ("/job/name", json!("other")),
        ("/job/conclusion", json!("failure")),
    ] {
        let mut f = Fixture::new();
        *f.w2.pointer_mut(pointer).unwrap() = value;
        refused(f.check());
    }
}

#[test]
fn s7_identity_and_required_hash_matrix() {
    for edit in [
        |f: &mut Fixture| f.s7.implementation_commit = "f".repeat(40),
        |f: &mut Fixture| f.s7.workflow_commit = "f".repeat(40),
        |f: &mut Fixture| f.s7.ci_run_id += 1,
        |f: &mut Fixture| f.s7.run_attempt += 1,
        |f: &mut Fixture| f.s7.job_id += 1,
        |f: &mut Fixture| f.s7.job_name = "other".into(),
        |f: &mut Fixture| f.s7.required_cases_sha256 = "f".repeat(64),
    ] {
        let mut f = Fixture::new();
        edit(&mut f);
        refused(f.check());
    }
    for expected in [
        S7Expectation {
            repository: "other/repo",
            ..expectation()
        },
        S7Expectation {
            workflow_path: "other.yml",
            ..expectation()
        },
        S7Expectation {
            job_name: "other",
            ..expectation()
        },
        S7Expectation {
            required: &[],
            ..expectation()
        },
    ] {
        let mut f = Fixture::new();
        let objects = f.retained();
        refused(verify_s7_result(&f.binding, &f.s7, &expected, &|r, max| {
            read_object(&objects, r, max)
        }));
    }
}

#[test]
fn raw_run_and_job_identity_matrix() {
    for (source, pointer, value) in [
        ("run", "/id", json!(124)),
        ("run", "/run_attempt", json!(3)),
        ("run", "/head_sha", json!("f".repeat(40))),
        ("run", "/conclusion", json!("failure")),
        ("run", "/path", json!("other.yml")),
        ("run", "/repository/full_name", json!("other/repo")),
        ("job", "/id", json!(457)),
        ("job", "/run_id", json!(124)),
        ("job", "/run_attempt", json!(3)),
        ("job", "/head_sha", json!("f".repeat(40))),
        ("job", "/name", json!("other")),
        ("job", "/conclusion", json!("failure")),
        ("job", "/id", json!("456")),
        ("run", "/run_attempt", Value::Null),
    ] {
        let mut f = Fixture::new();
        let object = if source == "run" {
            &mut f.run
        } else {
            &mut f.job
        };
        *object.pointer_mut(pointer).unwrap() = value;
        refused(f.check());
    }
}

#[test]
fn raw_run_event_missing_refuses() {
    let mut f = Fixture::new();
    f.run.as_object_mut().unwrap().remove("event");
    assert_raw_run_event_refused(&mut f);
}

fn assert_raw_run_event_refused(f: &mut Fixture) {
    let error = f.check().expect_err("must refuse raw run event");
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert_eq!(
        error.message,
        "DD-009 D9 v1 verify_s7: raw run event is not push or workflow_dispatch"
    );
}

#[test]
fn raw_run_event_pull_request_refuses() {
    let mut f = Fixture::new();
    f.run["event"] = json!("pull_request");
    assert_raw_run_event_refused(&mut f);
}

#[test]
fn raw_run_event_schedule_refuses() {
    let mut f = Fixture::new();
    f.run["event"] = json!("schedule");
    assert_raw_run_event_refused(&mut f);
}

#[test]
fn raw_run_event_non_string_refuses() {
    for event in [json!(123), Value::Null, json!(true), json!([]), json!({})] {
        let mut f = Fixture::new();
        f.run["event"] = event;
        assert_raw_run_event_refused(&mut f);
    }
}

#[test]
fn raw_run_event_pull_request_target_refuses() {
    let mut f = Fixture::new();
    f.run["event"] = json!("pull_request_target");
    assert_raw_run_event_refused(&mut f);
}

#[test]
fn raw_run_event_push_accepts() {
    let mut f = Fixture::new();
    f.run["event"] = json!("push");
    f.check().unwrap();
}

#[test]
fn cases_must_be_sorted_unique_and_cover_required() {
    for edit in [
        |f: &mut Fixture| f.w2["cases"].as_array_mut().unwrap().swap(0, 1),
        |f: &mut Fixture| f.w2["cases"][1] = f.w2["cases"][0].clone(),
        |f: &mut Fixture| f.w2["cases"][0]["case"] = json!("absent::one"),
        |f: &mut Fixture| {
            f.w2["cases"].as_array_mut().unwrap().remove(0);
        },
    ] {
        let mut f = Fixture::new();
        edit(&mut f);
        refused(f.check());
    }
}

#[test]
fn failed_or_ignored_required_case_refuses_even_with_consistent_counts_and_log() {
    for (outcome, token) in [("ignored", "ignored"), ("failed", "FAILED")] {
        let mut f = Fixture::new();
        f.w2["cases"][0]["outcome"] = json!(outcome);
        f.w2["counts"]["passed"] = json!(2);
        f.w2["counts"][outcome] = json!(1);
        f.s7.counts.passed = 2;
        if outcome == "failed" {
            f.s7.counts.failed = 1;
        } else {
            f.s7.counts.ignored = 1;
        }
        f.log = f.log.replace(
            "test alpha::one ... ok",
            &format!("test alpha::one ... {token}"),
        );
        let result = if outcome == "failed" {
            "1 passed; 1 failed; 0 ignored;"
        } else {
            "1 passed; 0 failed; 1 ignored;"
        };
        f.log = f.log.replace("2 passed; 0 failed; 0 ignored;", result);
        let cases: Vec<Case> = serde_json::from_value(f.w2["cases"].clone()).unwrap();
        assert_eq!(counts(cases.iter()), f.s7.counts);
        refused(f.check());
    }
}

#[test]
fn extra_target_refuses_even_with_matching_executable_and_log() {
    let mut f = Fixture::new();
    f.w2["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target": "zzz", "case": "extra", "outcome": "ok"}));
    f.w2["tested_executables"]
        .as_array_mut()
        .unwrap()
        .push(json!({"target": "zzz", "sha256": "f".repeat(64)}));
    f.w2["counts"]["expected"] = json!(4);
    f.w2["counts"]["passed"] = json!(4);
    f.s7.counts.expected = 4;
    f.s7.counts.passed = 4;
    for line in [
        "##[group]zzz",
        "test extra ... ok",
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;",
        "##[endgroup]",
    ] {
        f.log.push_str(&format!("{PREFIX}{line}\n"));
    }
    refused(f.check());
}

#[test]
fn extra_case_on_required_target_is_allowed_when_fully_corroborated() {
    let mut f = Fixture::new();
    f.w2["cases"].as_array_mut().unwrap().insert(
        2,
        json!({"target": "ha_target", "case": "delta", "outcome": "ok"}),
    );
    f.w2["counts"]["expected"] = json!(4);
    f.w2["counts"]["passed"] = json!(4);
    f.s7.counts.expected = 4;
    f.s7.counts.passed = 4;
    f.log = f
        .log
        .replace(
            "test beta ... ok\n",
            &format!("test beta ... ok\n{PREFIX}test delta ... ok\n"),
        )
        .replace("2 passed;", "3 passed;");
    f.check().unwrap();
}

#[test]
fn counts_must_match_s7_cases_and_outcomes() {
    for field in ["expected", "passed", "failed", "ignored"] {
        let mut f = Fixture::new();
        f.w2["counts"][field] = json!(99);
        refused(f.check());
    }
    let mut f = Fixture::new();
    f.w2["counts"]["expected"] = json!(4);
    f.s7.counts.expected = 4;
    refused(f.check());
    let mut f = Fixture::new();
    f.w2["counts"]["passed"] = json!(4);
    f.s7.counts.passed = 4;
    refused(f.check());
}

#[test]
fn tested_executables_must_match_required_targets_once_sorted() {
    for edit in [
        |f: &mut Fixture| {
            f.w2["tested_executables"].as_array_mut().unwrap().pop();
        },
        |f: &mut Fixture| f.w2["tested_executables"][1] = f.w2["tested_executables"][0].clone(),
        |f: &mut Fixture| {
            f.w2["tested_executables"]
                .as_array_mut()
                .unwrap()
                .swap(0, 1)
        },
        |f: &mut Fixture| f.w2["tested_executables"][1]["target"] = json!("zzz"),
        |f: &mut Fixture| f.w2["tested_executables"][0]["sha256"] = json!("D".repeat(64)),
    ] {
        let mut f = Fixture::new();
        edit(&mut f);
        refused(f.check());
    }
}

#[test]
fn executable_log_line_is_required_in_each_target_section() {
    for target in ["ha_target", "lib"] {
        let mut f = Fixture::new();
        f.replace_executable(target, "");
        refused(f.check());
    }
}

#[test]
fn executable_log_line_must_be_unique() {
    for (target, hash) in [("ha_target", "d".repeat(64)), ("lib", "e".repeat(64))] {
        let mut f = Fixture::new();
        let line = format!("tested-executable {target} sha256={hash}");
        f.replace_executable(target, &format!("{line}\n{PREFIX}{line}"));
        refused(f.check());
    }
}

#[test]
fn executable_log_target_must_match_current_section() {
    for (target, other, hash) in [
        ("ha_target", "lib", "d".repeat(64)),
        ("lib", "ha_target", "e".repeat(64)),
    ] {
        let mut f = Fixture::new();
        f.replace_executable(target, &format!("tested-executable {other} sha256={hash}"));
        refused(f.check());
    }
}

#[test]
fn executable_log_hash_must_match_w2() {
    for target in ["ha_target", "lib"] {
        let mut f = Fixture::new();
        f.replace_executable(
            target,
            &format!("tested-executable {target} sha256={}", "f".repeat(64)),
        );
        refused(f.check());
    }
}

#[test]
fn executable_log_uppercase_hex_refuses() {
    let mut f = Fixture::new();
    f.replace_executable(
        "ha_target",
        &format!("tested-executable ha_target sha256={}", "D".repeat(64)),
    );
    refused(f.check());
}

#[test]
fn executable_log_short_hex_refuses() {
    let mut f = Fixture::new();
    f.replace_executable(
        "lib",
        &format!("tested-executable lib sha256={}", "e".repeat(63)),
    );
    refused(f.check());
}

#[test]
fn executable_log_fields_and_spacing_are_exact() {
    for replacement in [
        format!(
            "tested-executable ha_target sha256={} extra",
            "d".repeat(64)
        ),
        "tested-executable ha_target".into(),
        format!("tested-executable  ha_target sha256={}", "d".repeat(64)),
        format!("tested-executable ha_target  sha256={}", "d".repeat(64)),
        format!("tested-executable ha_target sha256={} ", "d".repeat(64)),
        format!("tested-executable ha_target sha256=\t{}", "d".repeat(64)),
    ] {
        let mut f = Fixture::new();
        // A valid line follows so malformed-line rejection is not just the missing-line gate.
        let valid = format!("tested-executable ha_target sha256={}", "d".repeat(64));
        f.replace_executable("ha_target", &format!("{replacement}\n{PREFIX}{valid}"));
        refused(f.check());
    }
}

#[test]
fn executable_log_lines_in_non_required_section_are_ignored() {
    let mut f = Fixture::new();
    f.log = format!(
        "{PREFIX}##[group]unrelated\n{PREFIX}tested-executable malformed\n\
         {PREFIX}tested-executable lib sha256={}\n{PREFIX}##[endgroup]\n{}",
        "f".repeat(64),
        f.log
    );
    f.check().unwrap();
}

#[test]
fn executable_log_lines_outside_sections_are_ignored() {
    let mut f = Fixture::new();
    f.log = format!(
        "{PREFIX}tested-executable malformed\n{}{PREFIX}tested-executable lib sha256={}\n",
        f.log,
        "f".repeat(64)
    );
    f.check().unwrap();
}

#[test]
fn log_missing_duplicate_or_unterminated_sections_refuse() {
    for log in [
        Fixture::new()
            .log
            .replace(&format!("{PREFIX}##[group]ha_target\n"), ""),
        Fixture::new().log.repeat(2),
        Fixture::new()
            .log
            .trim_end_matches(&format!("{PREFIX}##[endgroup]\n"))
            .to_owned(),
        Fixture::new().log.replace(
            &format!("{PREFIX}##[endgroup]\n{PREFIX}##[group]lib"),
            &format!("{PREFIX}##[group]lib"),
        ),
    ] {
        let mut f = Fixture::new();
        f.log = log;
        refused(f.check());
    }
}

#[test]
fn case_outside_its_section_does_not_count() {
    for outside in [
        format!("{PREFIX}test alpha::one ... ok\n"),
        format!(
            "{PREFIX}##[group]unrelated\n{PREFIX}test alpha::one ... ok\n{PREFIX}##[endgroup]\n"
        ),
    ] {
        let mut f = Fixture::new();
        f.log = outside
            + &f.log
                .replace(&format!("{PREFIX}test alpha::one ... ok\n"), "");
        refused(f.check());
    }
    let mut f = Fixture::new();
    f.log = f
        .log
        .replace(&format!("{PREFIX}test alpha::one ... ok\n"), "");
    f.log = f.log.replace(
        "test gamma::three ... ok",
        &format!("test alpha::one ... ok\n{PREFIX}test gamma::three ... ok"),
    );
    refused(f.check());
}

#[test]
fn missing_or_malformed_timestamp_does_not_count() {
    for prefix in [
        "",
        "2026-12-04T12:34:56Z",
        "2026-12-04T12:34:56.Z ",
        "xxxx-12-04T12:34:56Z ",
        "2026-12-04T12:34:56+00:00 ",
    ] {
        let mut f = Fixture::new();
        f.log = f.log.replace(
            &format!("{PREFIX}test alpha::one"),
            &format!("{prefix}test alpha::one"),
        );
        refused(f.check());
    }
}

#[test]
fn timestamps_without_fraction_and_crlf_are_allowed() {
    let mut f = Fixture::new();
    f.log = f
        .log
        .replace(PREFIX, "2026-12-04T12:34:56Z ")
        .replace('\n', "\r\n");
    f.check().unwrap();
}

#[test]
fn case_lines_form_an_exact_multiset() {
    for replacement in [
        format!("test alpha::one ... ok\n{PREFIX}test alpha::one ... ok"),
        "test alpha::one ... ok extra".into(),
        "test alpha::one ... ignored".into(),
        "test different ... ok".into(),
    ] {
        let mut f = Fixture::new();
        f.log = f.log.replace("test alpha::one ... ok", &replacement);
        refused(f.check());
    }
}

#[test]
fn result_line_is_required_unique_and_matches_each_target() {
    let needle = "test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.1s";
    for replacement in [
        "".to_owned(),
        format!("{needle}\n{PREFIX}{needle}"),
        needle.replace("2 passed", "1 passed"),
        needle.replace("0 failed", "1 failed"),
        needle.replace("0 ignored", "1 ignored"),
        needle.replace("ok.", "FAILED."),
        needle.replace("2 passed", "two passed"),
    ] {
        let mut f = Fixture::new();
        f.log = f.log.replace(needle, &replacement);
        refused(f.check());
    }
}

#[test]
fn closed_wire_and_restricted_profile() {
    for pointer in [
        "",
        "/workflow",
        "/run",
        "/job",
        "/sources",
        "/sources/run",
        "/cases/0",
        "/counts",
        "/tested_executables/0",
    ] {
        let mut f = Fixture::new();
        let mut objects = f.retained();
        f.w2.pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(0));
        let bytes = serde_json::to_vec(&f.w2).unwrap();
        f.s7.retained_result = artifact(&bytes);
        objects.insert(f.s7.retained_result.name.clone(), bytes);
        refused(verify_s7_result(
            &f.binding,
            &f.s7,
            &expectation(),
            &|r, max| read_object(&objects, r, max),
        ));
    }
    for (pointer, value) in [
        ("/captured_unix_ms", json!(9_007_199_254_740_992u64)),
        ("/captured_unix_ms", json!(-1)),
        ("/captured_unix_ms", json!(1.5)),
        ("/workflow/blob_oid", json!("C".repeat(40))),
        ("/workflow/blob_oid", json!("a".repeat(39))),
        ("/cases/0/case", json!("")),
        ("/cases/0/target", json!("")),
        ("/cases/0/outcome", json!("OK")),
        ("/job/name", json!("x\n")),
        ("/job/name", json!("\u{e9}")),
        ("/job/name", json!("x".repeat(4097))),
        ("/run/id", json!(0)),
        ("/run/attempt", json!(0)),
        ("/job/id", json!(0)),
    ] {
        let mut f = Fixture::new();
        *f.w2.pointer_mut(pointer).unwrap() = value;
        refused(f.check());
    }
}

#[test]
fn noncanonical_duplicate_keys_and_malformed_w2_refuse() {
    for change in [
        |b: Vec<u8>| {
            let mut b = b;
            b.push(b'\n');
            b
        },
        |b: Vec<u8>| format!(" {}", String::from_utf8(b).unwrap()).into_bytes(),
        |b: Vec<u8>| {
            String::from_utf8(b)
                .unwrap()
                .replacen("{", "{\"schema\":\"vlite.s8-s7-result/1\",", 1)
                .into_bytes()
        },
        |_: Vec<u8>| b"not-json".to_vec(),
        |_: Vec<u8>| vec![b' '; 1_048_577],
    ] {
        let mut f = Fixture::new();
        let mut objects = f.retained();
        let bytes = change(objects.remove(&f.s7.retained_result.name).unwrap());
        f.s7.retained_result = artifact(&bytes);
        objects.insert(f.s7.retained_result.name.clone(), bytes);
        refused(verify_s7_result(
            &f.binding,
            &f.s7,
            &expectation(),
            &|r, max| read_object(&objects, r, max),
        ));
    }
}

#[test]
fn read_refusals_propagate_at_every_source() {
    for fail_at in 0..4 {
        let mut f = Fixture::new();
        let objects = f.retained();
        let call = RefCell::new(0);
        let error = verify_s7_result(&f.binding, &f.s7, &expectation(), &|r, max| {
            let index = *call.borrow();
            *call.borrow_mut() += 1;
            if index == fail_at {
                return Err(refusal("sentinel read refusal"));
            }
            read_object(&objects, r, max)
        })
        .unwrap_err();
        assert_eq!(
            error.message,
            "DD-009 D9 v1 verify_s7: sentinel read refusal"
        );
    }
}

#[test]
fn malformed_raw_sources_and_invalid_utf8_log_refuse() {
    for source in ["run", "job", "log"] {
        let mut f = Fixture::new();
        let mut objects = f.retained();
        let bytes = if source == "log" {
            vec![0xff]
        } else {
            b"not-json".to_vec()
        };
        let reference = artifact(&bytes);
        f.w2["sources"][source] = serde_json::to_value(&reference).unwrap();
        objects.insert(reference.name, bytes);
        let bytes = serde_json::to_vec(&f.w2).unwrap();
        f.s7.retained_result = artifact(&bytes);
        objects.insert(f.s7.retained_result.name.clone(), bytes);
        refused(verify_s7_result(
            &f.binding,
            &f.s7,
            &expectation(),
            &|r, max| read_object(&objects, r, max),
        ));
    }
}

#[test]
fn reader_checks_byte_bounds_even_if_callback_does_not() {
    for source in ["w2", "run", "job", "log"] {
        let mut f = Fixture::new();
        let objects = f.retained();
        let reference: ArtifactRef = if source == "w2" {
            f.s7.retained_result.clone()
        } else {
            serde_json::from_value(f.w2["sources"][source].clone()).unwrap()
        };
        let error = verify_s7_result(&f.binding, &f.s7, &expectation(), &|r, max| {
            if r == &reference {
                Ok(vec![b' '; max as usize + 1])
            } else {
                read_object(&objects, r, max)
            }
        })
        .unwrap_err();
        assert!(error.message.contains("exceeds"), "{}", error.message);
    }
}

#[test]
fn golden_vectors_hashes_and_complete_w2_acceptance() {
    let vectors: Value = serde_json::from_str(include_str!("s7_vectors.json")).unwrap();
    for vector in vectors["required_cases_sha256"].as_array().unwrap() {
        let cases: Vec<(&str, &str)> = vector["cases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (pair[0].as_str().unwrap(), pair[1].as_str().unwrap()))
            .collect();
        assert_eq!(
            required_cases_sha256(&cases).unwrap(),
            vector["sha256"].as_str().unwrap()
        );
    }
    let vector = &vectors["w2"];
    let bytes = vector["w2_canonical"].as_str().unwrap().as_bytes();
    assert_eq!(digest(bytes), vector["w2_raw_sha256"].as_str().unwrap());
    let w2: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(serde_json::to_vec(&w2).unwrap(), bytes);
    let s7: S7Evidence = serde_json::from_value(vector["s7_evidence"].clone()).unwrap();
    assert_eq!(s7.retained_result, artifact(bytes));
    assert_eq!(s7.retained_result.media_type, "application/json");
    let run: Value = serde_json::from_str(vector["run"].as_str().unwrap()).unwrap();
    assert_eq!(run["event"], "workflow_dispatch");
    let mut objects = BTreeMap::new();
    objects.insert(s7.retained_result.name.clone(), bytes.to_vec());
    for name in ["run", "job", "log"] {
        let raw = vector[name].as_str().unwrap().as_bytes();
        assert_eq!(
            digest(raw),
            vector[format!("{name}_sha256")].as_str().unwrap()
        );
        let reference: ArtifactRef = serde_json::from_value(w2["sources"][name].clone()).unwrap();
        let mut expected = artifact(raw);
        expected.media_type = if name == "log" {
            "text/plain"
        } else {
            "application/json"
        }
        .into();
        assert_eq!(reference, expected);
        objects.insert(reference.name, raw.to_vec());
    }
    verify_s7_result(&Fixture::new().binding, &s7, &expectation(), &|r, max| {
        read_object(&objects, r, max)
    })
    .unwrap();
}
