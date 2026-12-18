//! P5 (decision 41; `dd009-e7-scope.md`, section 17): S3's live readers,
//! read as G reads them (`LiveBindings`) over lane I's owner fixture,
//! `super::super::tests::World`. P4's own tests cover what each reader
//! checks; these pin what this file passes to it:
//! - WP-B1: the invocation's sets, the trusted binding's scope and the
//!   archive target bytes `connect` read, over a real approved ABSENT seed
//!   publication in the world's authority;
//! - provenance: G's binding and name, and the evidence pair's store, with
//!   its prefix as the W5 markers' root, over the S8 campaign's binding,
//!   the only one G's acceptance key admits;
//! - the prerequisites: the compiled W1b, and G's evidence reader at P4's
//!   and P3's bounds, over a complete W2 graph retained in the evidence
//!   pair.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::super::tests::{World, binding, s8_domain};
use super::*;
use crate::server::{
    authority::AuthorityStore,
    cloud_backup::{self as cloud, Cond, Sets, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, ArtifactRef, EvidenceRef, LiveBindings, PrerequisiteKind, SemanticDigest,
        acceptance_key,
    },
    tenant_provisioning::{
        d9_readers::policy::PolicyStatus, guard, seed, seed::no_readers_authorization as b1,
    },
};

const MIB: u64 = 1024 * 1024;
/// WP-B1's ABSENT approval, canonical as WP-B1 writes it. Its SHA-256 is the
/// chain's `configuration_sha256`, G's semantic approval digest.
const APPROVAL: &[u8] = br#"{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}"#;
const STAMP: &str = "2026-12-05T12:00:00.0000000Z ";
/// G reads an acceptance's revision back before provenance, which doesn't
/// use it.
const REVISION: &str = "0x8DD0000000000001";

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

/// The archive target file's exact bytes, as every invocation over the owner
/// fixture connected with them.
fn connected_target() -> Vec<u8> {
    World::new()
        .invoked(binding(|_| {}))
        .unwrap()
        .archive_target_bytes()
        .to_vec()
}

/// A world whose authority holds a seed genesis's approved ABSENT
/// publication for the fixture binding's tenant, installation and scope,
/// published with `target` as the archive target file's bytes; the fixture
/// binding at the lineage that publication created; and the chain's
/// no-readers authorization as the run actor retains it, with the chain's
/// original approval digest.
struct Seeded {
    world: World,
    binding: CampaignBinding,
    wp_b1: EvidenceRef,
    /// Decision 23(d)'s route receipt digest for the publication's seed
    /// receipt, over its exact bytes in the authority, LF included.
    not_activated: String,
    _staging: tempfile::TempDir,
}

impl Seeded {
    fn new(target: &[u8]) -> Self {
        let world = World::new();
        let fixture = binding(|_| {});
        let prefix = fixture.scope.authority.prefix.clone();
        let authority = AuthorityStore::new(world.authority.clone(), prefix.clone());
        let staging = tempfile::tempdir().unwrap();
        let config =
            seed::SeedConfig::new(3, seed::Encryption::None, br#"{"mode":"empty"}"#).unwrap();
        b1::approved_publish(
            &seed::bootstrap::Publish {
                authority: &authority,
                sets: &Sets::new(
                    world.authority.clone(),
                    world.archive.clone(),
                    false,
                    prefix.clone(),
                ),
                guards: &guard::Guards::new(world.authority.clone(), &prefix),
                policy: &cloud::fake::policy_capture(),
                installation: &fixture.scope.installation_id,
                scope: &fixture.scope.scope_id,
                staging: staging.path(),
                seed_id: &"a".repeat(32),
                config: &config,
            },
            &b1::AbsentSeedApproval::new(fixture.scope.tenant_id.clone(), "absent-v1").unwrap(),
            target,
        )
        .unwrap();
        let lineage = authority.read().unwrap().record.lineage;
        let authorization = world
            .authority
            .get(
                &format!(
                    "{prefix}seed-origins/v1/{}/no-readers-authorization.json",
                    fixture.scope.tenant_id
                ),
                MIB,
            )
            .unwrap()
            .bytes;
        let wp_b1 = EvidenceRef {
            artifact: world.retain(&authorization, "application/json"),
            semantic_digest: Some(SemanticDigest {
                protocol: "vlite.wp-b1-approval/1".into(),
                value: sha_hex(APPROVAL),
            }),
        };
        let receipt = world
            .authority
            .get(
                &format!(
                    "{prefix}seed-origins/v1/{}/seed-receipt.json",
                    fixture.scope.tenant_id
                ),
                MIB,
            )
            .unwrap()
            .bytes;
        assert_eq!(receipt.last(), Some(&b'\n'), "the seed receipt ends in LF");
        let not_activated =
            sha_hex(format!("vlite.not-activated/1\n{}", sha_hex(&receipt)).as_bytes());
        Self {
            world,
            binding: binding(|value| value["scope"]["lineage"] = lineage.into()),
            wp_b1,
            not_activated,
            _staging: staging,
        }
    }

    fn invoked(&self) -> TrustedInvocation {
        self.world.invoked(self.binding.clone()).unwrap()
    }

    /// G's candidate fixture for the trusted binding, with the retained
    /// WP-B1 evidence, after `edit`.
    fn candidate(&self, edit: impl FnOnce(&mut D9Candidate)) -> D9Candidate {
        let mut candidate: D9Candidate =
            serde_json::from_value(qualification::tests::candidate()).unwrap();
        candidate.binding = self.binding.clone();
        candidate.wp_b1 = self.wp_b1.clone();
        edit(&mut candidate);
        candidate
    }
}

/// G's WP-B1 reader runs P4's over the invocation: the approved ABSENT
/// chain of the trusted binding's scope, published with the archive target
/// bytes `connect` read, qualifies its own authorization and approval
/// digest.
#[test]
fn p5_s3_wp_b1_verifies_the_chain_of_the_invocations_scope_and_target() {
    let seeded = Seeded::new(&connected_target());
    LiveBindings::verify_wp_b1(&seeded.invoked(), &seeded.candidate(|_| {}))
        .expect("the chain the invocation's scope and target name qualifies");
}

/// The scope is the trusted binding's, which `connect` equated with the live
/// authority record, never the candidate's: G checks the candidate's binding
/// against the trusted one itself (`check_candidate`).
#[test]
fn p5_s3_wp_b1_reads_the_trusted_bindings_scope_not_the_candidates() {
    let seeded = Seeded::new(&connected_target());
    let invocation = seeded.invoked();
    for case in ["tenant", "installation", "scope", "lineage"] {
        let candidate = seeded.candidate(|candidate| {
            let scope = &mut candidate.binding.scope;
            match case {
                "tenant" => scope.tenant_id = "f".repeat(32),
                "installation" => scope.installation_id = "another-installation".into(),
                "scope" => scope.scope_id = "another-scope".into(),
                _ => scope.lineage = "f".repeat(16),
            }
        });
        LiveBindings::verify_wp_b1(&invocation, &candidate)
            .unwrap_or_else(|error| panic!("{case}: {}", error.message));
    }
}

/// The target is the exact bytes `connect` read: a chain published with the
/// same target re-serialized doesn't bind them, and P4's refusal is G's 409.
#[test]
fn p5_s3_wp_b1_binds_the_target_bytes_the_invocation_connected_with() {
    let connected = connected_target();
    let spaced = String::from_utf8(connected.clone())
        .unwrap()
        .replace(',', ", ");
    let seeded = Seeded::new(spaced.as_bytes());
    let invocation = seeded.invoked();
    assert_eq!(invocation.archive_target_bytes(), connected);
    refused(
        LiveBindings::verify_wp_b1(&invocation, &seeded.candidate(|_| {})),
        "WP-B1 seed-origin chain refused",
        "a chain published with the target re-serialized",
    );
}

/// R-AUDIT-F5 (decision 23(d)): a staged run of a bootstrap transfer marks
/// its `work` invocation with the transfer's `route_receipt_digest`, and
/// G's WP-B1 reader binds it to the seed receipt of the chain it verified,
/// over the real approved ABSENT publication, before any claim. The
/// correct digest qualifies; a well-formed wrong one refuses, naming the
/// field. A routed transfer's run (no digest), an unmarked `work`
/// invocation and d9-accept's publication call point check nothing more.
#[test]
fn r_audit_f5_wp_b1_binds_a_staged_bootstraps_route_receipt_digest() {
    let seeded = Seeded::new(&connected_target());
    let candidate = seeded.candidate(|_| {});
    let staged = |digest: Option<String>| seeded.invoked().staged_transfer(digest);
    LiveBindings::verify_wp_b1(&staged(Some(seeded.not_activated.clone())), &candidate)
        .expect("decision 23(d)'s digest for the seed receipt qualifies");
    LiveBindings::verify_wp_b1(&staged(None), &candidate)
        .expect("a routed transfer's staged run binds no bootstrap digest");
    LiveBindings::verify_wp_b1(&seeded.invoked(), &candidate)
        .expect("an unmarked work invocation binds none");
    let mut changed = seeded.not_activated[..63].to_owned();
    changed.push(if seeded.not_activated.ends_with('0') {
        '1'
    } else {
        '0'
    });
    for (case, digest) in [
        ("one digit changed", changed),
        ("the fixtures' placeholder", "a".repeat(64)),
        (
            "Run B's",
            "659c06e53a40a8a6917c32c102bd0efcbc5b49ecaa0ccc15670f5fd77740b7c3".to_owned(),
        ),
    ] {
        refused(
            LiveBindings::verify_wp_b1(&staged(Some(digest)), &candidate),
            "route_receipt_digest",
            case,
        );
    }
    let publication = staged(Some("a".repeat(64))).at_publication(seeded.wp_b1.artifact.clone());
    LiveBindings::verify_wp_b1(&publication, &candidate)
        .expect("d9-accept's publication has no transfer to bind");
}

/// G's name for `binding`'s acceptance: its key under the operations root.
fn acceptance_name(binding: &CampaignBinding) -> String {
    format!(
        "{}{}",
        binding.scope.operations.prefix,
        acceptance_key(binding).unwrap()
    )
}

/// W5's marker for `binding`'s acceptance under the evidence `prefix`, from
/// W5's frozen layout: `{prefix}control/v1/revoked/{h}.json`, where `{h}` is
/// the 64-hex stem of G's acceptance key.
fn marker(prefix: &str, binding: &CampaignBinding) -> String {
    let key = acceptance_key(binding).unwrap();
    let stem = key
        .strip_prefix("dd009-d9/acceptances/")
        .and_then(|rest| rest.strip_suffix(".json"))
        .unwrap();
    format!("{prefix}control/v1/revoked/{stem}.json")
}

/// G's provenance reader reads the W5 markers in the evidence pair, under
/// its prefix (`c4/` in the owner fixture): this acceptance's marker
/// anywhere else, in another pair's store or under another prefix, doesn't
/// revoke it, and the marker under the evidence prefix does.
#[test]
fn p5_s3_provenance_reads_the_markers_in_the_evidence_pair_under_its_prefix() {
    let world = World::new();
    let binding = binding(s8_domain);
    let invocation = world.invoked(binding.clone()).unwrap();
    let evidence = invocation.evidence().scope().prefix.clone();
    assert_eq!(evidence, "c4/", "the owner fixture's evidence prefix");
    let name = acceptance_name(&binding);
    let check =
        || LiveBindings::acceptance_provenance(&invocation, &binding, &name, b"{}", REVISION);
    check().expect("an unrevoked acceptance qualifies");
    let operations = invocation.operations().store().clone();
    for (store, at) in [
        (&world.evidence, marker("", &binding)),
        (&world.evidence, marker("s8/", &binding)),
        (
            &world.evidence,
            marker(&binding.scope.authority.prefix, &binding),
        ),
        (
            &world.evidence,
            marker(&binding.scope.operations.prefix, &binding),
        ),
        (&world.authority, marker(&evidence, &binding)),
        (&world.archive, marker(&evidence, &binding)),
        (&operations, marker(&evidence, &binding)),
    ] {
        store.put(&at, b"{}", Cond::Create).unwrap();
    }
    check().expect("a marker outside the evidence pair's prefix does not revoke");
    world
        .evidence
        .put(&marker(&evidence, &binding), b"{}", Cond::Create)
        .unwrap();
    refused(
        check(),
        "acceptance is revoked",
        "the marker under the evidence pair's prefix",
    );
}

/// The name is G's, checked as given: it must be the binding's acceptance
/// key under its operations root.
#[test]
fn p5_s3_provenance_checks_the_name_g_read_back() {
    let world = World::new();
    let binding = binding(s8_domain);
    let invocation = world.invoked(binding.clone()).unwrap();
    let key = acceptance_key(&binding).unwrap();
    for (case, name) in [
        ("the bare key", key.clone()),
        ("another root", format!("control/other-operations/{key}")),
        (
            "the authority root",
            format!("{}{key}", binding.scope.authority.prefix),
        ),
    ] {
        refused(
            LiveBindings::acceptance_provenance(&invocation, &binding, &name, b"{}", REVISION),
            "acceptance is not the binding's key under the trusted operations root",
            case,
        );
    }
}

/// An approved copy of the compiled W1b, as an approval would make it.
fn approved() -> AcceptorPolicy {
    let mut policy = super::super::acceptor_policy().unwrap();
    policy.status = PolicyStatus::Approved;
    policy
}

/// A tested executable's SHA-256 in the fixture: one per target.
fn executable(target: &str) -> String {
    sha_hex(target.as_bytes())
}

/// A complete W2 result for `policy`'s `s3-b2` entry at `commit`, every
/// required case ok, as P4's prerequisite tests build one. Its raw run, job
/// and log captures are retained in `world`'s evidence pair, and the raw log
/// leads with `filler` bytes of unstamped output, which P3 skips.
fn w2_result(world: &World, policy: &AcceptorPolicy, commit: &str, filler: usize) -> Value {
    let entry = policy
        .capabilities
        .iter()
        .find(|entry| entry.kind == PrerequisiteKind::S3B2)
        .unwrap();
    let run = json!({
        "id": 41,
        "run_attempt": 1,
        "event": "push",
        "head_sha": commit,
        "conclusion": "success",
        "path": policy.s7.workflow_path,
        "repository": {"full_name": "mahpate/Vlite"},
    });
    let run = world.retain(&serde_json::to_vec(&run).unwrap(), "application/json");
    let job = json!({
        "id": 42,
        "run_id": 41,
        "run_attempt": 1,
        "head_sha": commit,
        "name": entry.job_name,
        "conclusion": "success",
    });
    let job = world.retain(&serde_json::to_vec(&job).unwrap(), "application/json");
    let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for case in &entry.required_cases {
        targets.entry(&case.target).or_default().push(&case.case);
    }
    let mut log = "x".repeat(filler);
    log.push('\n');
    for (target, cases) in &targets {
        let n = cases.len();
        let group = if *target == "lib" {
            format!("lib ({n} named tests)")
        } else {
            (*target).to_owned()
        };
        log += &format!("{STAMP}##[group]{group}\n");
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
    let log = world.retain(log.as_bytes(), "text/plain");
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
    json!({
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
    })
}

/// The `s3-b2` prerequisite at `commit` whose evidence is `result`, as the
/// D9 producer records it: with no semantic digest.
fn s3_b2(commit: &str, result: ArtifactRef) -> Prerequisite {
    Prerequisite {
        kind: PrerequisiteKind::S3B2,
        implementation_commit: commit.into(),
        protocol: "vlite.s3-b2/1".into(),
        evidence: EvidenceRef {
            artifact: result,
            semantic_digest: None,
        },
    }
}

/// G's prerequisite reader reads the compiled W1b, as P1 parses it, and no
/// other policy: a W2 graph that qualifies under an approved copy is refused
/// at P4's status check while the compiled W1b is the draft, and qualifies
/// once it is approved.
#[test]
fn p5_s3_prerequisite_reads_the_compiled_acceptor_policy() {
    let world = World::new();
    let binding = binding(|_| {});
    let invocation = world.invoked(binding.clone()).unwrap();
    let commit = &binding.candidate_commit;
    let result = w2_result(&world, &approved(), commit, 0);
    let prerequisite = s3_b2(
        commit,
        world.retain(&serde_json::to_vec(&result).unwrap(), "application/json"),
    );
    verify_prerequisite_under(&invocation, &binding, &prerequisite, &approved())
        .expect("the W2 graph qualifies under an approved copy of the compiled W1b");
    let read = LiveBindings::verify_prerequisite(&invocation, &binding, &prerequisite);
    if super::super::acceptor_policy().unwrap().status == PolicyStatus::Approved {
        read.expect("once the compiled W1b is approved, G's reader qualifies the graph");
    } else {
        refused(
            read,
            "prerequisite acceptor policy is not approved",
            "the compiled W1b is the draft",
        );
    }
}

/// Every read is G's evidence reader over the evidence pair, at the bound
/// P4 or P3 asks for: a raw job log above G's 1 MiB is read at the log's
/// 64 MiB, and a W2 result above its 1 MiB bound is refused by G's reader,
/// whose refusal passes through unchanged.
#[test]
fn p5_s3_prerequisite_reads_through_gs_evidence_reader_at_each_bound() {
    let world = World::new();
    let binding = binding(|_| {});
    let invocation = world.invoked(binding.clone()).unwrap();
    let commit = &binding.candidate_commit;
    let result = w2_result(&world, &approved(), commit, MIB as usize);
    let log: ArtifactRef = serde_json::from_value(result["sources"]["log"].clone()).unwrap();
    assert!(log.byte_length > MIB && log.media_type == "text/plain");
    let bytes = serde_json::to_vec(&result).unwrap();
    let prerequisite = s3_b2(commit, world.retain(&bytes, "application/json"));
    verify_prerequisite_under(&invocation, &binding, &prerequisite, &approved())
        .expect("a raw job log above 1 MiB is read at the log's bound");
    let mut padded = bytes;
    padded.resize(MIB as usize + 1, b' ');
    let oversized = s3_b2(commit, world.retain(&padded, "application/json"));
    let expected = invocation
        .read_evidence(&oversized.evidence.artifact, MIB)
        .expect_err("G's reader refuses a W2 result above its bound");
    let error = verify_prerequisite_under(&invocation, &binding, &oversized, &approved())
        .expect_err("a W2 result above its 1 MiB bound");
    assert_eq!(
        (error.status, error.code, &error.message),
        (expected.status, expected.code, &expected.message),
        "G's reader's refusal, unchanged"
    );
    assert!(
        expected
            .message
            .contains("reference is not a bounded content address"),
        "{}",
        expected.message
    );
}
