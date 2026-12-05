use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    sync::{Arc, Mutex},
};

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::super::tests::{EVIDENCE_PREFIX, NOW, World, binding};
use super::*;
use crate::server::{
    cloud_backup::{Blob, Cond, ObjectStore, StoreError, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, ArtifactRef, LiveBindings,
    },
    tenant_provisioning::d9_readers::s7::required_cases_sha256,
};

const MIB: u64 = 1_048_576;
const STAMP: &str = "2026-12-04T12:00:00.0000000Z ";

struct ObservedStore {
    inner: Arc<dyn ObjectStore>,
    reads: Mutex<Vec<(String, u64)>>,
}

impl ObjectStore for ObservedStore {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.reads.lock().unwrap().push((name.into(), max));
        self.inner.get(name, max)
    }

    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        self.inner.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.inner.put(name, bytes, cond)
    }

    fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
        self.inner.put_file(name, path, cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.inner.delete(name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.inner.list(prefix)
    }
}

struct Graph {
    world: World,
    observed: Arc<ObservedStore>,
    invocation: TrustedInvocation,
    result: Value,
    s7: S7Evidence,
}

impl Graph {
    fn new(large_log: bool) -> Self {
        let mut world = World::new();
        let observed = Arc::new(ObservedStore {
            inner: world.evidence.clone(),
            reads: Mutex::default(),
        });
        world.evidence = observed.clone();
        let invocation = world.invoked(binding(|_| {})).unwrap();
        let policy = super::super::acceptor_policy().unwrap();
        let commit = &invocation.binding().candidate_commit;
        let run = world.retain(
            &serde_json::to_vec(&json!({
                "id": 41, "run_attempt": 1, "event": "push",
                "head_sha": commit, "conclusion": "success",
                "path": policy.s7.workflow_path,
                "repository": {"full_name": policy.repository},
            }))
            .unwrap(),
            "application/json",
        );
        let job = world.retain(
            &serde_json::to_vec(&json!({
                "id": 42, "run_id": 41, "run_attempt": 1,
                "head_sha": commit, "name": policy.s7.job_name,
                "conclusion": "success",
            }))
            .unwrap(),
            "application/json",
        );
        let required: Vec<_> = policy
            .s7
            .required_cases
            .iter()
            .map(|case| (case.target.as_str(), case.case.as_str()))
            .collect();
        assert_eq!(required.len(), 121, "compiled W1b S7 fixture coverage");
        let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (target, case) in &required {
            targets.entry(target).or_default().push(case);
        }
        let mut log = String::new();
        if large_log {
            log.push_str(&"padding\n".repeat(140_000));
        }
        for (target, cases) in &targets {
            let n = cases.len();
            let group = if *target == "lib" {
                format!("lib ({n} named tests)")
            } else {
                (*target).into()
            };
            log += &format!("{STAMP}##[group]{group}\n");
            log += &format!(
                "{STAMP}tested-executable {target} sha256={}\n",
                sha_hex(target.as_bytes())
            );
            for case in cases {
                log += &format!("{STAMP}test {case} ... ok\n");
            }
            log += &format!(
                "{STAMP}test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s\n{STAMP}##[endgroup]\n"
            );
        }
        let log = world.retain(log.as_bytes(), "text/plain");
        if large_log {
            assert!(log.byte_length > MIB && log.byte_length <= 64 * MIB);
        }
        let n = required.len();
        let cases: Vec<_> = required
            .iter()
            .map(|(target, case)| json!({"target": target, "case": case, "outcome": "ok"}))
            .collect();
        let executables: Vec<_> = targets
            .keys()
            .map(|target| json!({"target": target, "sha256": sha_hex(target.as_bytes())}))
            .collect();
        let result = json!({
            "schema": "vlite.s8-s7-result/1",
            "repository": policy.repository, "head_sha": commit,
            "workflow": {
                "path": policy.s7.workflow_path,
                "commit": "c".repeat(40), "blob_oid": "d".repeat(40),
            },
            "run": {"id": 41, "attempt": 1, "conclusion": "success"},
            "job": {"id": 42, "name": policy.s7.job_name, "conclusion": "success"},
            "sources": {"run": run, "job": job, "log": log},
            "cases": cases,
            "counts": {"expected": n, "passed": n, "failed": 0, "ignored": 0},
            "tested_executables": executables, "captured_unix_ms": NOW,
        });
        let mut s7: S7Evidence =
            serde_json::from_value(qualification::tests::candidate()["s7"].clone()).unwrap();
        s7.implementation_commit = commit.clone();
        s7.workflow_commit = "c".repeat(40);
        s7.ci_run_id = 41;
        s7.run_attempt = 1;
        s7.job_id = 42;
        s7.job_name = policy.s7.job_name;
        s7.required_cases_sha256 = required_cases_sha256(&required).unwrap();
        s7.counts = serde_json::from_value(result["counts"].clone()).unwrap();
        Self {
            world,
            observed,
            invocation,
            result,
            s7,
        }
    }

    fn retain_result(&mut self) {
        self.s7.retained_result = self.world.retain(
            &serde_json::to_vec(&self.result).unwrap(),
            "application/json",
        );
    }

    fn verify(&self) -> Result<(), ApiError> {
        LiveBindings::verify_s7(&self.invocation, self.invocation.binding(), &self.s7)
    }

    fn source(&self, key: &str) -> ArtifactRef {
        serde_json::from_value(self.result["sources"][key].clone()).unwrap()
    }
}

#[track_caller]
fn refused(result: Result<(), ApiError>, message: &str) {
    let error = result.expect_err("untrusted S7 must refuse");
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "qualification_missing");
    assert_eq!(
        error.message, message,
        "refusal must pass through unchanged"
    );
}

#[test]
fn complete_w1b_graph_uses_evidence_store_and_exact_bounds() {
    let mut graph = Graph::new(false);
    graph.retain_result();
    assert!(graph.verify().is_ok(), "complete W1b S7 must pass");
    let expected: Vec<_> = [
        (graph.s7.retained_result.clone(), MIB),
        (graph.source("run"), MIB),
        (graph.source("job"), MIB),
        (graph.source("log"), 64 * MIB),
    ]
    .into_iter()
    .map(|(artifact, max)| (format!("{EVIDENCE_PREFIX}{}", artifact.name), max))
    .collect();
    assert_eq!(*graph.observed.reads.lock().unwrap(), expected);
    graph.observed.reads.lock().unwrap().clear();
    graph.invocation = graph
        .invocation
        .at_publication(graph.s7.retained_result.clone());
    assert!(
        graph.verify().is_ok(),
        "publication uses the same S7 reader"
    );
    assert_eq!(*graph.observed.reads.lock().unwrap(), expected);
}

#[test]
fn log_above_one_mib_passes_at_sixty_four_mib() {
    let mut graph = Graph::new(true);
    graph.retain_result();
    assert!(graph.verify().is_ok(), "large text/plain S7 log must pass");
    assert_eq!(
        graph.observed.reads.lock().unwrap().last().unwrap().1,
        64 * MIB
    );
}

#[test]
fn expectation_pins_w1b_job_and_workflow() {
    for wrong_job in [true, false] {
        let mut graph = Graph::new(false);
        if wrong_job {
            graph.result["job"]["name"] = json!("another-job");
            graph.s7.job_name = "another-job".into();
        } else {
            graph.result["workflow"]["path"] = json!(".github/workflows/another.yml");
        }
        graph.retain_result();
        refused(
            graph.verify(),
            "DD-009 D9 v1 verify_s7: W2 identity, workflow or successful invocation differs",
        );
    }
}

#[test]
fn expectation_requires_every_w1b_case() {
    let mut graph = Graph::new(false);
    graph.result["cases"].as_array_mut().unwrap().pop();
    graph.result["counts"]["expected"] = json!(120);
    graph.result["counts"]["passed"] = json!(120);
    graph.s7.counts = serde_json::from_value(graph.result["counts"].clone()).unwrap();
    graph.retain_result();
    refused(
        graph.verify(),
        "DD-009 D9 v1 verify_s7: a required case is missing or not ok",
    );
}

#[test]
fn raw_log_retention_revision_is_enforced() {
    let mut graph = Graph::new(false);
    graph.result["sources"]["log"]["retention_revision"] = json!("another-revision");
    graph.retain_result();
    refused(
        graph.verify(),
        "DD-009 E7 lane I: the retained artifact is not at its retention revision",
    );
}

#[test]
fn raw_log_missing_from_evidence_refuses_even_when_in_archive() {
    let mut graph = Graph::new(false);
    let log = graph.source("log");
    let name = format!("{EVIDENCE_PREFIX}{}", log.name);
    let bytes = graph.world.evidence.get(&name, 64 * MIB).unwrap().bytes;
    graph
        .world
        .archive
        .put(&name, &bytes, Cond::Create)
        .unwrap();
    graph
        .world
        .authority
        .put(&name, &bytes, Cond::Create)
        .unwrap();
    graph.world.evidence.delete(&name).unwrap();
    graph.observed.reads.lock().unwrap().clear();
    graph.retain_result();
    refused(
        graph.verify(),
        "DD-009 E7 lane I: the retained artifact could not be read: NotFound",
    );
}

#[test]
fn w2_head_sha_must_match_candidate_commit() {
    let mut graph = Graph::new(false);
    graph.result["head_sha"] = json!("e".repeat(40));
    graph.s7.implementation_commit = "e".repeat(40);
    graph.retain_result();
    refused(
        graph.verify(),
        "DD-009 D9 v1 verify_s7: W2 identity, workflow or successful invocation differs",
    );
}
