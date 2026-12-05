//! Decision 41 section 1.6: [`verify_prerequisite`] over the CI child's W1b
//! file (made approved here) and, for a kind's entry, a complete retained
//! W2 graph for its job: the result and its raw run, job and log captures,
//! read through G's content-address checks.

use std::{cell::RefCell, collections::BTreeMap};

use serde_json::{Value, json};

use super::*;
use crate::server::{
    cloud_backup::sha_hex,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, EvidenceRef, SemanticDigest,
    },
    tenant_provisioning::d9_readers::policy::{CapabilityPolicy, parse_acceptor_policy},
};

/// The CI child's W1b draft, which P5 builds in once approved.
const POLICY: &[u8] = include_bytes!("s8-acceptor-policy.json");
const STAMP: &str = "2026-12-04T12:00:00.0000000Z ";

struct World {
    objects: BTreeMap<String, Vec<u8>>,
    reads: RefCell<Vec<(String, u64)>>,
    binding: CampaignBinding,
    policy: AcceptorPolicy,
    prerequisite: Prerequisite,
}

fn retain(
    objects: &mut BTreeMap<String, Vec<u8>>,
    bytes: Vec<u8>,
    media_type: &str,
) -> ArtifactRef {
    let digest = sha_hex(&bytes);
    let reference = ArtifactRef {
        name: format!("objects/{digest}"),
        raw_sha256: digest,
        byte_length: bytes.len() as u64,
        media_type: media_type.into(),
        retention_revision: "0x8DD0000000000001".into(),
    };
    objects.insert(reference.name.clone(), bytes);
    reference
}

fn entry(policy: &mut AcceptorPolicy, kind: PrerequisiteKind) -> &mut CapabilityPolicy {
    policy
        .capabilities
        .iter_mut()
        .find(|entry| entry.kind == kind)
        .unwrap()
}

/// A tested executable's SHA-256 in the fixture: one per target.
fn executable(target: &str) -> String {
    sha_hex(target.as_bytes())
}

impl World {
    /// `s3-b2`, as [`World::for_kind`] makes it.
    fn new() -> Self {
        Self::for_kind(PrerequisiteKind::S3B2, |_| {})
    }

    /// The approved policy, and a complete W2 graph for its `kind` entry's
    /// job at the candidate commit, with every required case `ok`. `edit`
    /// changes the W2 result before it is retained; the raw captures stay
    /// as they are.
    fn for_kind(kind: PrerequisiteKind, edit: impl FnOnce(&mut Value)) -> Self {
        let mut policy = parse_acceptor_policy(POLICY).unwrap();
        policy.status = PolicyStatus::Approved;
        let entry = entry(&mut policy, kind).clone();
        let binding: CampaignBinding =
            serde_json::from_value(qualification::tests::candidate()["binding"].clone()).unwrap();
        let commit = binding.candidate_commit.clone();
        let mut objects = BTreeMap::new();
        let run = json!({
            "id": 41,
            "run_attempt": 1,
            "event": "push",
            "head_sha": commit,
            "conclusion": "success",
            "path": policy.s7.workflow_path,
            "repository": {"full_name": "mahpate/Vlite"},
        });
        let run = retain(
            &mut objects,
            serde_json::to_vec(&run).unwrap(),
            "application/json",
        );
        let job = json!({
            "id": 42,
            "run_id": 41,
            "run_attempt": 1,
            "head_sha": commit,
            "name": entry.job_name,
            "conclusion": "success",
        });
        let job = retain(
            &mut objects,
            serde_json::to_vec(&job).unwrap(),
            "application/json",
        );
        let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for case in &entry.required_cases {
            targets.entry(&case.target).or_default().push(&case.case);
        }
        let mut log = String::new();
        for (target, cases) in &targets {
            let n = cases.len();
            let group = if *target == "lib" {
                format!("lib ({n} named tests)")
            } else {
                (*target).to_owned()
            };
            log += &format!("{STAMP}##[group]{group}\n");
            // P3b's tested-executable line; P3 ignores it.
            log += &format!(
                "{STAMP}tested-executable {target} sha256={}\n",
                executable(target)
            );
            for case in cases {
                log += &format!("{STAMP}test {case} ... ok\n");
            }
            log += &format!(
                "{STAMP}test result: ok. {n} passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.00s\n"
            );
            log += &format!("{STAMP}##[endgroup]\n");
        }
        let log = retain(&mut objects, log.into_bytes(), "text/plain");
        let cases: Vec<Value> = entry
            .required_cases
            .iter()
            .map(|case| json!({"target": case.target, "case": case.case, "outcome": "ok"}))
            .collect();
        let executables: Vec<Value> = targets
            .keys()
            .map(|target| json!({"target": target, "sha256": executable(target)}))
            .collect();
        let n = cases.len();
        let mut result = json!({
            "schema": "vlite.s8-s7-result/1",
            "repository": "mahpate/Vlite",
            "head_sha": commit,
            "workflow": {
                "path": policy.s7.workflow_path,
                "commit": "c".repeat(40),
                "blob_oid": "d".repeat(40),
            },
            "run": {"id": 41, "attempt": 1, "conclusion": "success"},
            "job": {"id": 42, "name": entry.job_name, "conclusion": "success"},
            "sources": {"run": run, "job": job, "log": log},
            "cases": cases,
            "counts": {"expected": n, "passed": n, "failed": 0, "ignored": 0},
            "tested_executables": executables,
            "captured_unix_ms": 1_796_400_000_000_u64,
        });
        edit(&mut result);
        let result = retain(
            &mut objects,
            serde_json::to_vec(&result).unwrap(),
            "application/json",
        );
        let protocol = match kind {
            PrerequisiteKind::S2C => "vlite.s2-c/1",
            PrerequisiteKind::S3B2 => "vlite.s3-b2/1",
            PrerequisiteKind::CrS41 => "vlite.cr-s4-1/1",
        };
        let prerequisite = Prerequisite {
            kind,
            implementation_commit: commit,
            protocol: protocol.into(),
            evidence: EvidenceRef {
                artifact: result,
                semantic_digest: None,
            },
        };
        Self {
            objects,
            reads: RefCell::default(),
            binding,
            policy,
            prerequisite,
        }
    }

    /// G's `artifact()` contract: the exact retained bytes, by name, raw
    /// SHA-256 and length, within `max`.
    fn read(&self, artifact: &ArtifactRef, max: u64) -> Result<Vec<u8>, ApiError> {
        self.reads.borrow_mut().push((artifact.name.clone(), max));
        let unretained = || {
            ApiError::new(
                StatusCode::CONFLICT,
                "qualification_missing",
                "test reader: not retained",
            )
        };
        let bytes = self.objects.get(&artifact.name).ok_or_else(unretained)?;
        if bytes.len() as u64 > max
            || bytes.len() as u64 != artifact.byte_length
            || sha_hex(bytes) != artifact.raw_sha256
        {
            return Err(unretained());
        }
        Ok(bytes.clone())
    }

    fn verify(&self) -> Result<(), ApiError> {
        verify_prerequisite(
            &self.binding,
            &self.prerequisite,
            &self.policy,
            &|artifact, max| self.read(artifact, max),
        )
    }
}

#[track_caller]
fn refused(result: Result<(), ApiError>, check: &str, case: &str) {
    let error = result.expect_err(case);
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "qualification_missing"),
        "{case}: {}",
        error.message
    );
    assert!(error.message.contains(check), "{case}: {}", error.message);
}

#[test]
fn prerequisite_s3_b2_accepts_its_retained_w2_result_under_the_approved_policy() {
    let world = World::new();
    world
        .verify()
        .expect("s3-b2's retained W2 result for its entry's job and cases qualifies");
    let w2 = &world.prerequisite.evidence.artifact.name;
    let reads = world.reads.borrow();
    let bounds: Vec<u64> = reads
        .iter()
        .filter(|(name, _)| name == w2)
        .map(|(_, max)| *max)
        .collect();
    assert!(
        !bounds.is_empty() && bounds.iter().all(|max| *max == 1_048_576),
        "the W2 result is read within its 1 MiB bound: {reads:?}"
    );
}

#[test]
fn prerequisite_cr_s4_1_accepts_its_retained_w2_result_across_its_targets() {
    let world = World::for_kind(PrerequisiteKind::CrS41, |_| {});
    let targets: Vec<&str> = world.policy.capabilities[2]
        .required_cases
        .iter()
        .map(|case| case.target.as_str())
        .collect();
    assert!(targets.contains(&"lib") && targets.contains(&"server_reader_apply_cli"));
    world
        .verify()
        .expect("cr-s4-1's retained W2 result for its entry's job and cases qualifies");
}

#[test]
fn prerequisite_refuses_a_protocol_other_than_the_compiled_one() {
    for (kind, protocol) in [
        (PrerequisiteKind::S3B2, "vlite.s3-b2/2"),
        (PrerequisiteKind::S3B2, "vlite.cr-s4-1/1"),
        (PrerequisiteKind::S3B2, ""),
        (PrerequisiteKind::CrS41, "vlite.cr-s4-1/2"),
        (PrerequisiteKind::CrS41, "vlite.s3-b2/1"),
        (PrerequisiteKind::S2C, "vlite.s2-c/2"),
        (PrerequisiteKind::S2C, "vlite.s3-b2/1"),
    ] {
        let mut world = World::for_kind(kind, |_| {});
        world.prerequisite.protocol = protocol.into();
        refused(
            world.verify(),
            "prerequisite protocol is not the compiled one",
            protocol,
        );
    }
}

#[test]
fn prerequisite_refuses_a_draft_policy_or_an_entry_that_is_not_its_own() {
    let mut world = World::new();
    world.policy.status = PolicyStatus::Draft;
    refused(
        world.verify(),
        "prerequisite acceptor policy is not approved",
        "a draft policy",
    );
    let mut world = World::new();
    entry(&mut world.policy, PrerequisiteKind::S3B2).protocol = "vlite.s3-b2/2".into();
    refused(
        world.verify(),
        "prerequisite policy entry names another protocol",
        "an entry naming another protocol",
    );
    let mut world = World::new();
    entry(&mut world.policy, PrerequisiteKind::S3B2).kind = PrerequisiteKind::S2C;
    refused(
        world.verify(),
        "prerequisite has no acceptor policy entry",
        "no s3-b2 entry",
    );
}

#[test]
fn prerequisite_s3_b2_entry_must_name_its_accepted_residuals() {
    let unnamed = "prerequisite policy entry does not name its accepted residuals";
    for name in ["RS7-B06-spool", "D6"] {
        let mut world = World::new();
        entry(&mut world.policy, PrerequisiteKind::S3B2)
            .residuals
            .retain(|text| !text.starts_with(name));
        refused(world.verify(), unnamed, name);
    }
    // A longer name is another residual.
    for (name, longer) in [("RS7-B06-spool:", "RS7-B06-spool-2:"), ("D6:", "D60:")] {
        let mut world = World::new();
        for text in &mut entry(&mut world.policy, PrerequisiteKind::S3B2).residuals {
            *text = text.replacen(name, longer, 1);
        }
        refused(world.verify(), unnamed, longer);
    }
}

#[test]
fn prerequisite_s2_c_and_cr_s4_1_entries_must_name_each_of_their_five_residuals() {
    for kind in [PrerequisiteKind::S2C, PrerequisiteKind::CrS41] {
        let mut world = World::for_kind(kind, |_| {});
        let residuals = entry(&mut world.policy, kind).residuals.clone();
        assert_eq!(residuals.len(), 5, "{kind:?}");
        for (index, text) in residuals.iter().enumerate() {
            let mut world = World::for_kind(kind, |_| {});
            entry(&mut world.policy, kind).residuals.remove(index);
            refused(
                world.verify(),
                "prerequisite policy entry does not name its accepted residuals",
                text,
            );
        }
    }
}

#[test]
fn prerequisite_refuses_a_semantic_digest_nothing_verifies() {
    let mut world = World::new();
    world.prerequisite.evidence.semantic_digest = Some(SemanticDigest {
        protocol: "vlite.s3-b2/1".into(),
        value: "1".repeat(64),
    });
    refused(
        world.verify(),
        "prerequisite evidence carries a semantic digest nothing verifies",
        "a semantic digest",
    );
}

#[test]
fn prerequisite_w2_must_be_the_entrys_job_cases_and_commit() {
    let identity = "prerequisite S3B2 W2 result refused (DD-009 D9 v1 verify_s7: W2 identity, workflow or successful invocation differs)";
    let world = World::for_kind(PrerequisiteKind::S3B2, |result| {
        result["job"]["name"] = json!("ha-azurite");
    });
    refused(world.verify(), identity, "the S7 job's result");
    let mut world = World::new();
    world.prerequisite.implementation_commit = "a".repeat(40);
    refused(world.verify(), identity, "another implementation commit");
    let world = World::for_kind(PrerequisiteKind::S3B2, |result| {
        result["cases"].as_array_mut().unwrap().pop();
        let n = result["cases"].as_array().unwrap().len();
        result["counts"] = json!({"expected": n, "passed": n, "failed": 0, "ignored": 0});
    });
    refused(
        world.verify(),
        "prerequisite S3B2 W2 result refused (DD-009 D9 v1 verify_s7: a required case is missing or not ok)",
        "a missing required case",
    );
}

#[test]
fn prerequisite_s2_c_accepts_its_retained_w2_result() {
    World::for_kind(PrerequisiteKind::S2C, |_| {})
        .verify()
        .expect("s2-c's retained W2 result for its entry's job and cases qualifies");
}

#[test]
fn prerequisite_read_refusals_keep_the_readers_error() {
    let mut world = World::new();
    let w2 = world.prerequisite.evidence.artifact.name.clone();
    world.objects.remove(&w2);
    let error = world.verify().expect_err("an unretained W2 result");
    assert_eq!(error.message, "test reader: not retained");
    // The raw log, which only P3's verifier reads.
    let mut world = World::new();
    let logs: Vec<String> = world
        .objects
        .iter()
        .filter(|(_, bytes)| bytes.starts_with(STAMP.as_bytes()))
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(logs.len(), 1);
    world.objects.remove(&logs[0]);
    let error = world.verify().expect_err("an unretained raw log");
    assert_eq!(error.message, "test reader: not retained");
}

#[test]
fn prerequisite_a_malformed_w2_result_refuses() {
    let named =
        json!({"run": {"id": 41, "attempt": 1}, "job": {"id": 42}, "workflow": {"commit": "c"}});
    for (case, bytes, check) in [
        (
            "not JSON",
            b"not json".to_vec(),
            "prerequisite W2 result is malformed",
        ),
        (
            "no run",
            serde_json::to_vec(&json!({"job": {"id": 42}})).unwrap(),
            "prerequisite W2 result names no run, job or workflow",
        ),
        (
            "no counts",
            serde_json::to_vec(&named).unwrap(),
            "prerequisite W2 result has no counts",
        ),
    ] {
        let mut world = World::new();
        world.prerequisite.evidence.artifact =
            retain(&mut world.objects, bytes, "application/json");
        refused(world.verify(), check, case);
    }
}
