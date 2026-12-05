//! DD-009 E7, packet G's tests. Item 0 pins the frozen D9 wire (decision
//! 35(f)):
//! - it parses and re-encodes to the same JSON value;
//! - every literal is closed;
//! - every object denies unknown fields;
//! - the prerequisites are exactly three.
//!
//! Packet G adds publication/readback and the red-first refusal matrix.
//! The wire fixtures remain shared with B's tests; accepted live readers in
//! this module are test doubles, never campaign or process qualification.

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
    fn trusted_binding(&self) -> Result<CampaignBinding, ApiError> {
        Err(missing("test context"))
    }
    fn operations_store(&self) -> Result<(&dyn ObjectStore, &str), ApiError> {
        Err(missing("test operations store"))
    }
    fn acceptance_provenance(
        &self,
        _: &CampaignBinding,
        _: &str,
        _: &[u8],
        _: &str,
    ) -> Result<(), ApiError> {
        Err(missing("test retention"))
    }
    fn authorize(&self, _: &D9Candidate, _: &AuthenticatedAcceptor) -> Result<(), ApiError> {
        Err(missing("test authorization"))
    }
    fn verify_target(&self, _: &D9Candidate) -> Result<(), ApiError> {
        Err(missing("test target"))
    }
    fn verify_prerequisite(&self, _: &CampaignBinding, _: &Prerequisite) -> Result<(), ApiError> {
        Err(missing("test prerequisite"))
    }
    fn verify_capacity(&self, _: &D9Candidate, _: &CapacityFile) -> Result<(), ApiError> {
        Err(missing("test capacity approval"))
    }
    fn verify_s7(&self, _: &CampaignBinding, _: &S7Evidence) -> Result<(), ApiError> {
        Err(missing("test S7 approval"))
    }
    fn verify_wp_b1(&self, _: &D9Candidate) -> Result<(), ApiError> {
        Err(missing("test WP-B1 approval"))
    }
}

#[test]
fn unread_evidence_and_unpublished_acceptance_refuse() {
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
    assert!(refused(
        publish_acceptance(&store, ROOT, candidate, &acceptor, &c4, &Unread).map(drop)
    ));
    assert!(refused(
        read_acceptance(&store, ROOT, &candidate.binding).map(drop)
    ));
    let invocation = Invocation {
        binding: &candidate.binding,
    };
    assert!(refused(
        verify(&acceptance, &invocation, &c4, &Unread).map(drop)
    ));
}

/// The operations root: the binding's operations prefix, byte for byte
/// (item 0 amendment 2's `{operations_prefix}/`).
const ROOT: &str = "control/tenant-operations/";

const RG: &str =
    "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";

fn scoped_candidate() -> D9Candidate {
    let mut candidate: D9Candidate = serde_json::from_value(candidate()).unwrap();
    candidate.binding.resource_group_id = RG.into();
    candidate.binding.subscription_id = "82506e98-9fdb-41f5-ab67-031005041a26".into();
    for (workload, name) in [
        (&mut candidate.binding.principals.drv, "drv"),
        (&mut candidate.binding.principals.gw, "gw"),
        (&mut candidate.binding.principals.w0, "w0"),
    ] {
        workload.resource_id =
            format!("{RG}/providers/microsoft.managedidentity/userassignedidentities/{name}");
    }
    candidate
}

#[test]
fn acceptance_key_excludes_candidate_evidence_and_build() {
    let original = scoped_candidate();
    let key = acceptance_key(&original.binding).expect("S8 acceptance key");
    let mut changed = original.clone();
    changed.binding.binary_sha256 = "0".repeat(64);
    changed.binding.candidate_commit = "1".repeat(40);
    changed.binding.phase1_plan = changed.binding.phase2_plan.clone();
    assert_eq!(key, acceptance_key(&changed.binding).unwrap());
    changed.binding.scope.tenant_id = "1".repeat(32);
    assert_ne!(key, acceptance_key(&changed.binding).unwrap());
}

#[test]
fn foreign_resource_group_refuses() {
    let mut candidate = scoped_candidate();
    candidate.binding.resource_group_id.push_str("-foreign");
    assert_eq!(
        acceptance_key(&candidate.binding).unwrap_err().code,
        "qualification_missing"
    );
}

/// Owner reconciliation with item 0 amendment 2: each store is exactly the
/// form `campaign_binding::scope_of` resolves for a managed-identity
/// target, and the key binds the authority and operations stores.
#[test]
fn amendment2_every_store_is_the_resolved_form_and_keyed() {
    let original = scoped_candidate();
    let key = acceptance_key(&original.binding).expect("resolved stores");
    type Mutation = fn(&mut TrustedStoreScope);
    let refused: [(&str, Mutation); 9] = [
        ("short account", |s| {
            s.account = "ab".into();
            s.endpoint = "https://ab.blob.core.windows.net".into();
        }),
        ("upper-case account", |s| {
            s.account = "VliteTarget".into();
            s.endpoint = "https://VliteTarget.blob.core.windows.net".into();
        }),
        ("another account's endpoint", |s| {
            s.endpoint = "https://othertarget.blob.core.windows.net".into()
        }),
        ("plain http", |s| {
            s.endpoint = "http://vlitetarget.blob.core.windows.net".into()
        }),
        ("endpoint with a path", |s| {
            s.endpoint.push_str("/vlitetarget")
        }),
        ("invalid container", |s| s.container = "-data".into()),
        ("prefix without its root slash", |s| {
            s.prefix = "authority".into()
        }),
        ("absolute prefix", |s| s.prefix = "/authority/".into()),
        ("parent segment", |s| {
            s.prefix = "authority/../other/".into()
        }),
    ];
    for role in 0..3 {
        for (what, mutate) in refused {
            let mut changed = original.clone();
            mutate(match role {
                0 => &mut changed.binding.scope.authority,
                1 => &mut changed.binding.scope.operations,
                _ => &mut changed.binding.archive,
            });
            assert_eq!(
                acceptance_key(&changed.binding).unwrap_err().code,
                "qualification_missing",
                "role {role}: {what}"
            );
        }
    }
    let mut changed = original.clone();
    changed.binding.scope.operations.prefix = "control/other-operations/".into();
    assert_ne!(key, acceptance_key(&changed.binding).unwrap(), "operations");
    let mut changed = original.clone();
    changed.binding.scope.authority.container = "other-coordination".into();
    assert_ne!(key, acceptance_key(&changed.binding).unwrap(), "authority");
}

struct Live {
    candidate: D9Candidate,
    store: Memory,
    artifacts: std::collections::BTreeMap<String, Vec<u8>>,
    trusted: CampaignBinding,
    observed_runtime: Runtime,
    now: u64,
    unavailable: Option<&'static str>,
}

impl Live {
    fn new() -> Self {
        let mut candidate = scoped_candidate();
        let measurement = b"retained measurement".to_vec();
        let file = serde_json::to_vec(&json!({
            "schema": "vlite.writer-image-capacity/1",
            "writer_profile": "disposable-v1",
            "measurement_profile_id": "measured-s8",
            "measurement_sha256": crate::server::cloud_backup::sha_hex(&measurement),
            "platform": {
                "os": "linux", "architecture": "x86_64", "filesystem": "ext4",
                "binary_sha256": candidate.binding.binary_sha256,
            },
            "budget_bytes": 1000000, "overhead_bytes": 10, "free_reserve_bytes": 10,
            "restore_envelope": {
                "max_database_bytes": 10, "max_bundle_bytes": 10,
                "max_replay_segment_bytes": 10, "max_restored_bytes": 20,
                "additional_peak_bytes": 100, "additional_peak_inodes": 10,
            }
        }))
        .unwrap();
        let mut artifacts = std::collections::BTreeMap::new();
        let mut retain = |bytes: Vec<u8>| {
            let digest = crate::server::cloud_backup::sha_hex(&bytes);
            let reference = ArtifactRef {
                name: format!("objects/{digest}"),
                raw_sha256: digest,
                byte_length: bytes.len() as u64,
                media_type: "application/json".into(),
                retention_revision: "protected-revision".into(),
            };
            artifacts.insert(reference.name.clone(), bytes);
            reference
        };
        candidate.capacity.file = retain(file);
        candidate.capacity.measurement = retain(measurement);
        candidate.capacity.approved_record = retain(b"accepted capacity".to_vec());
        candidate.s7.retained_result = retain(b"accepted S7 process evidence".to_vec());
        candidate.archive_target = retain(b"trusted target".to_vec());
        candidate.binding.phase1_plan = retain(b"phase one".to_vec());
        candidate.binding.phase2_plan = retain(b"phase two".to_vec());
        candidate.binding.principals.drv.incarnation = retain(b"drv".to_vec());
        candidate.binding.principals.gw.incarnation = retain(b"gw".to_vec());
        candidate.binding.principals.w0.incarnation = retain(b"w0".to_vec());
        for prerequisite in &mut candidate.prerequisites {
            prerequisite.evidence.artifact =
                retain(format!("{:?}", prerequisite.kind).into_bytes());
        }
        candidate.wp_b1.artifact = retain(b"seed authorization".to_vec());
        candidate.c4.foundation = retain(b"foundation".to_vec());
        candidate.c4.producer_policy_approval = retain(b"producer policy".to_vec());
        candidate.acceptor_policy = retain(b"acceptor policy".to_vec());
        let trusted = candidate.binding.clone();
        let observed_runtime = Runtime {
            image_digest: trusted.image_digest.clone(),
            binary_sha256: trusted.binary_sha256.clone(),
            platform: trusted.platform.clone(),
        };
        Self {
            candidate,
            store: Memory::default(),
            artifacts,
            trusted,
            observed_runtime,
            now: 1_700_000_100_000,
            unavailable: None,
        }
    }

    fn check(&self, source: &'static str) -> Result<(), ApiError> {
        if self.unavailable == Some(source) {
            Err(missing(source))
        } else {
            Ok(())
        }
    }

    fn c4(&self) -> VerifiedCampaignC4 {
        VerifiedCampaignC4::for_test(
            self.candidate.c4.foundation_digest.clone(),
            self.candidate.c4.binding_digest.clone(),
            serde_json::from_value(tagged("vlite.s8-c4-live/1", '6')).unwrap(),
            self.candidate.wp_b1.artifact.clone(),
            C4Stage::SeedPreflight {
                seed_intent: self.candidate.archive_target.clone(),
                seed_receipt: self.candidate.archive_target.clone(),
            },
        )
    }

    fn acceptor(&self) -> AuthenticatedAcceptor {
        AuthenticatedAcceptor {
            principal: self.candidate.binding.principals.drv.principal.clone(),
            authentication_kind: "entra-managed-identity".into(),
        }
    }

    fn publish(&self) -> D9Acceptance {
        publish_acceptance(
            &self.store,
            ROOT,
            &self.candidate,
            &self.acceptor(),
            &self.c4(),
            self,
        )
        .expect("publish accepted S8 evidence")
    }

    fn verify(&self, acceptance: &D9Acceptance) -> Result<VerifiedSuffixQualification, ApiError> {
        verify(
            acceptance,
            &Invocation {
                binding: &self.candidate.binding,
            },
            &self.c4(),
            self,
        )
    }
}

impl LiveBindings for Live {
    fn runtime(&self) -> Result<Runtime, ApiError> {
        self.check("runtime")?;
        Ok(self.observed_runtime.clone())
    }
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError> {
        self.check("capacity")?;
        self.artifact(&self.candidate.capacity.file)
    }
    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError> {
        self.artifacts
            .get(&artifact.name)
            .cloned()
            .ok_or_else(|| missing("unreadable test artifact"))
    }
    fn now_unix_ms(&self) -> Result<u64, ApiError> {
        self.check("clock")?;
        Ok(self.now)
    }
    fn trusted_binding(&self) -> Result<CampaignBinding, ApiError> {
        self.check("context")?;
        Ok(self.trusted.clone())
    }
    fn operations_store(&self) -> Result<(&dyn ObjectStore, &str), ApiError> {
        self.check("operations")?;
        Ok((&self.store, ROOT))
    }
    fn acceptance_provenance(
        &self,
        _: &CampaignBinding,
        _: &str,
        _: &[u8],
        _: &str,
    ) -> Result<(), ApiError> {
        self.check("retention")
    }
    fn authorize(&self, _: &D9Candidate, _: &AuthenticatedAcceptor) -> Result<(), ApiError> {
        self.check("authorization")
    }
    fn verify_target(&self, _: &D9Candidate) -> Result<(), ApiError> {
        self.check("target")
    }
    fn verify_prerequisite(
        &self,
        _: &CampaignBinding,
        prerequisite: &Prerequisite,
    ) -> Result<(), ApiError> {
        self.check(match prerequisite.kind {
            PrerequisiteKind::S2C => "S2 C",
            PrerequisiteKind::S3B2 => "S3 B2",
            PrerequisiteKind::CrS41 => "CR-S4-1",
        })
    }
    fn verify_capacity(&self, _: &D9Candidate, _: &CapacityFile) -> Result<(), ApiError> {
        self.check("capacity approval")
    }
    fn verify_s7(&self, _: &CampaignBinding, _: &S7Evidence) -> Result<(), ApiError> {
        self.check("S7 approval")
    }
    fn verify_wp_b1(&self, _: &D9Candidate) -> Result<(), ApiError> {
        self.check("WP-B1 approval")
    }
}

#[test]
fn positive_publish_read_verify_and_exact_retry() {
    let live = Live::new();
    let accepted = live.publish();
    assert_eq!(
        accepted,
        read_acceptance(&live.store, ROOT, &live.candidate.binding).unwrap()
    );
    assert_eq!(accepted, live.publish());
    let verified = live.verify(&accepted).unwrap();
    assert_eq!(verified.measurement_profile(), "measured-s8");
    // Section 16: G's qualification carries the verified capacity file's
    // measurement, exactly what an attempt registers under.
    assert_eq!(
        verified.measurement(),
        &MeasurementProfile {
            measurement_profile_id: "measured-s8".into(),
            capacity_profile_digest: accepted.candidate.capacity.file.raw_sha256.clone(),
        }
    );
}

#[test]
fn changed_or_missing_retained_evidence_refuses_every_invocation() {
    let mut live = Live::new();
    let accepted = live.publish();
    let names: Vec<_> = live.artifacts.keys().cloned().collect();
    for name in names {
        let bytes = live
            .artifacts
            .insert(name.clone(), b"changed".to_vec())
            .unwrap();
        assert!(live.verify(&accepted).is_err(), "changed {name}");
        live.artifacts.remove(&name);
        assert!(live.verify(&accepted).is_err(), "missing {name}");
        live.artifacts.insert(name, bytes);
    }
    assert!(live.verify(&accepted).is_ok());
}

#[test]
fn contradictory_candidate_cannot_create_parallel_acceptance() {
    let mut live = Live::new();
    let accepted = live.publish();
    live.candidate.s7.job_id += 1;
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err()
    );
    assert_eq!(
        accepted,
        read_acceptance(&live.store, ROOT, &live.candidate.binding).unwrap()
    );
}

#[test]
fn each_unavailable_or_revoked_live_source_refuses() {
    let mut live = Live::new();
    let accepted = live.publish();
    for source in [
        "runtime",
        "capacity",
        "clock",
        "context",
        "operations",
        "retention",
        "authorization",
        "target",
        "S2 C",
        "S3 B2",
        "CR-S4-1",
        "capacity approval",
        "S7 approval",
        "WP-B1 approval",
    ] {
        live.unavailable = Some(source);
        assert_eq!(
            live.verify(&accepted).unwrap_err().code,
            "qualification_missing",
            "{source}"
        );
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err(),
            "retry must recheck {source}"
        );
    }
    live.unavailable = None;
    assert!(live.verify(&accepted).is_ok());
}

#[test]
fn binary_image_and_platform_are_rechecked_after_publication() {
    let mut live = Live::new();
    let accepted = live.publish();
    let runtime = live.observed_runtime.clone();
    live.observed_runtime.binary_sha256 = "0".repeat(64);
    assert!(
        live.verify(&accepted).is_err(),
        "binary hash must be rechecked"
    );
    live.observed_runtime = runtime.clone();
    live.observed_runtime.image_digest = format!("sha256:{}", "0".repeat(64));
    assert!(live.verify(&accepted).is_err(), "image must be rechecked");
    live.observed_runtime = runtime.clone();
    live.observed_runtime.platform.filesystem = "other".into();
    assert!(
        live.verify(&accepted).is_err(),
        "filesystem must be rechecked"
    );
    live.observed_runtime = runtime.clone();
    live.observed_runtime.platform.architecture = "aarch64".into();
    assert!(
        live.verify(&accepted).is_err(),
        "architecture must be rechecked"
    );
    live.observed_runtime = runtime;
    live.observed_runtime.platform.os = "windows".into();
    assert!(live.verify(&accepted).is_err(), "OS must be rechecked");
}

#[test]
fn trusted_context_cannot_be_selected_by_record_or_invocation() {
    let live = Live::new();
    let accepted = live.publish();
    for pointer in [
        "/scope/tenant_id",
        "/scope/lineage",
        "/scope/installation_id",
        "/scope/scope_id",
        "/scope/authority/account",
        "/scope/authority/prefix",
        "/scope/operations/container",
        "/scope/operations/prefix",
        "/archive/account",
        "/archive/prefix",
        "/archive_target_digest/value",
        "/run_id",
        "/resource_group_id",
        "/binary_sha256",
    ] {
        let binding = serde_json::to_value(&live.candidate.binding).unwrap();
        let changed: CampaignBinding =
            serde_json::from_value(set(binding, pointer, json!("foreign"))).unwrap();
        assert!(
            verify(
                &accepted,
                &Invocation { binding: &changed },
                &live.c4(),
                &live
            )
            .is_err(),
            "{pointer}"
        );
        let mut forged = accepted.clone();
        forged.candidate.binding = changed.clone();
        assert!(
            verify(
                &forged,
                &Invocation { binding: &changed },
                &live.c4(),
                &live
            )
            .is_err(),
            "record-selected {pointer}"
        );
    }
}

#[test]
fn missing_store_record_receipt_or_provenance_never_qualifies() {
    let live = Live::new();
    let accepted = live.publish();
    let key = store_key(ROOT, &acceptance_key(&live.candidate.binding).unwrap());
    live.store.remove(&key);
    assert!(
        live.verify(&accepted).is_err(),
        "in-memory acceptance is not a grant"
    );
    live.store.set_raw(&key, &canonical(&accepted).unwrap());
    let receipt_key = store_key(
        ROOT,
        &format!("dd009-d9/{}", accepted.publication_verification.name),
    );
    let receipt_bytes = live.store.raw(&receipt_key).unwrap();
    live.store.remove(&receipt_key);
    assert!(live.verify(&accepted).is_err(), "missing receipt");
    live.store.set_raw(&receipt_key, &receipt_bytes);
    assert!(
        live.verify(&accepted).is_err(),
        "rewritten receipt revision"
    );
}

#[test]
fn expiry_and_not_yet_valid_refuse_including_exact_retries() {
    let mut live = Live::new();
    let accepted = live.publish();
    for now in [
        live.candidate.valid_from_unix_ms - 1,
        live.candidate.expires_unix_ms,
        live.candidate.expires_unix_ms + 1,
    ] {
        live.now = now;
        assert!(live.verify(&accepted).is_err());
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err()
        );
    }
}

#[test]
fn c4_foundation_binding_and_seed_approval_are_checked() {
    let live = Live::new();
    let accepted = live.publish();
    for field in 0..3 {
        let mut foundation = live.candidate.c4.foundation_digest.clone();
        let mut binding = live.candidate.c4.binding_digest.clone();
        let mut seed = live.candidate.wp_b1.artifact.clone();
        match field {
            0 => foundation.value = "0".repeat(64),
            1 => binding.value = "0".repeat(64),
            _ => seed.raw_sha256 = "0".repeat(64),
        }
        let c4 = VerifiedCampaignC4::for_test(
            foundation,
            binding,
            live.c4().live_digest().clone(),
            seed,
            live.c4().stage().clone(),
        );
        assert!(
            verify(
                &accepted,
                &Invocation {
                    binding: &live.candidate.binding
                },
                &c4,
                &live
            )
            .is_err()
        );
    }
}

#[test]
fn invalid_s7_counts_build_and_provenance_refuse_before_publication() {
    for pointer in [
        "/s7/counts/expected",
        "/s7/counts/passed",
        "/s7/ci_run_id",
        "/s7/run_attempt",
        "/s7/job_id",
    ] {
        let mut live = Live::new();
        live.candidate = serde_json::from_value(set(
            serde_json::to_value(&live.candidate).unwrap(),
            pointer,
            json!(0),
        ))
        .unwrap();
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err(),
            "{pointer}"
        );
        assert!(live.store.names().is_empty(), "{pointer} writes nothing");
    }
    for pointer in ["/s7/counts/failed", "/s7/counts/ignored"] {
        let mut live = Live::new();
        live.candidate = serde_json::from_value(set(
            serde_json::to_value(&live.candidate).unwrap(),
            pointer,
            json!(1),
        ))
        .unwrap();
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err(),
            "{pointer}"
        );
    }
    let mut live = Live::new();
    live.candidate.s7.implementation_commit = "0".repeat(40);
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err()
    );
}

#[test]
fn capacity_measurement_and_target_cannot_be_mixed() {
    let mut live = Live::new();
    live.candidate.archive_target_digest.value = "0".repeat(64);
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err(),
        "target semantic digest must agree with trusted binding"
    );
    let mut live = Live::new();
    live.candidate.capacity.measurement = live.candidate.capacity.approved_record.clone();
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err(),
        "measurement must agree with capacity file"
    );
}

#[test]
fn unauthenticated_or_wrong_acceptor_and_root_refuse() {
    let live = Live::new();
    let mut acceptor = live.acceptor();
    acceptor.authentication_kind = "open-development".into();
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &acceptor,
            &live.c4(),
            &live
        )
        .is_err()
    );
    acceptor = live.acceptor();
    acceptor.principal = live.candidate.binding.principals.run.clone();
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &acceptor,
            &live.c4(),
            &live
        )
        .is_err()
    );
    assert!(
        publish_acceptance(
            &live.store,
            "foreign",
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err()
    );
    assert!(live.store.names().is_empty());
}

#[test]
fn ambiguous_create_is_adopted_only_after_exact_readback() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let live = Live::new();
    live.store
        .fault(Op::Put, "/acceptances/", Fault::After, 0, 1);
    let accepted = live.publish();
    assert!(live.verify(&accepted).is_ok());
    let live = Live::new();
    live.store
        .fault(Op::Put, "/acceptances/", Fault::Before, 0, 1);
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &live.c4(),
            &live
        )
        .is_err()
    );
    assert!(read_acceptance(&live.store, ROOT, &live.candidate.binding).is_err());
    assert!(live.verify(&live.publish()).is_ok());
}

#[test]
fn failed_readback_or_receipt_persistence_is_not_success() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    for (op, needle, skip) in [
        (Op::Put, "dd009-d9/objects/", 0),
        (Op::Put, "/acceptances/", 0),
        (Op::Get, "/acceptances/", 1),
        (Op::Get, "dd009-d9/objects/", 1),
    ] {
        let live = Live::new();
        live.store.fault(op, needle, Fault::Refuse, skip, 1);
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err(),
            "{op:?} {needle}"
        );
    }
}

#[test]
fn canonical_wire_rejects_duplicate_unsafe_null_and_noncanonical_bytes() {
    let candidate = scoped_candidate();
    let bytes = canonical(&candidate).unwrap();
    assert_eq!(decode::<D9Candidate>(&bytes).unwrap(), candidate);
    let mut whitespace = bytes.clone();
    whitespace.push(b'\n');
    assert!(decode::<D9Candidate>(&whitespace).is_err());
    let text = String::from_utf8(bytes).unwrap();
    let duplicate = text.replacen(
        "\"schema\":",
        "\"schema\":\"vlite.dd009-d9-candidate/1\",\"schema\":",
        1,
    );
    assert!(decode::<D9Candidate>(duplicate.as_bytes()).is_err());
    let mut unsafe_number = candidate.clone();
    unsafe_number.s7.ci_run_id = MAX_SAFE_UINT + 1;
    assert!(canonical(&unsafe_number).is_err());
    let mut unicode = candidate.clone();
    unicode.s7.job_name = "\u{00e9}".into();
    assert!(canonical(&unicode).is_err());
    let null = text.replacen("\"artifact\":", "\"semantic_digest\":null,\"artifact\":", 1);
    assert!(decode::<D9Candidate>(null.as_bytes()).is_err());
    let exponent = text.replace("\"job_id\":2", "\"job_id\":2e0");
    assert!(decode::<D9Candidate>(exponent.as_bytes()).is_err());
}

#[test]
fn key_length_frames_prevent_ambiguous_scope_concatenation() {
    let mut first = scoped_candidate().binding;
    first.scope.installation_id = "ab".into();
    first.scope.scope_id = "c".into();
    let mut second = first.clone();
    second.scope.installation_id = "a".into();
    second.scope.scope_id = "bc".into();
    assert_ne!(
        acceptance_key(&first).unwrap(),
        acceptance_key(&second).unwrap()
    );
    assert_eq!(store_key("ops//", "key"), "ops//key");
    assert!(check_root(ROOT.trim_end_matches('/'), &scoped_candidate().binding).is_err());
}

#[test]
fn malformed_scope_prerequisites_and_missing_approvals_refuse() {
    for (pointer, replacement) in [
        ("/binding/scope/tenant_id", json!("")),
        ("/binding/scope/lineage", json!("not-hex")),
        ("/binding/directory_id", json!("unknown")),
        ("/binding/principals/drv/client_id", json!("unknown")),
        (
            "/binding/archive/endpoint",
            json!("https://host?credential=redacted"),
        ),
        ("/binding/archive/prefix", json!("../foreign")),
        ("/wp_b1/semantic_digest/value", json!("")),
        ("/c4/foundation_digest/algorithm", json!("unknown")),
        ("/c4/binding_digest/domain", json!("unknown")),
        ("/prerequisites/0/kind", json!("s3-b2")),
        (
            "/prerequisites/1/implementation_commit",
            json!("0".repeat(40)),
        ),
        ("/capacity/approved_record/retention_revision", json!("")),
        ("/s7/retained_result/name", json!("objects/missing")),
    ] {
        let mut live = Live::new();
        live.candidate = serde_json::from_value(set(
            serde_json::to_value(&live.candidate).unwrap(),
            pointer,
            replacement,
        ))
        .unwrap();
        assert!(
            publish_acceptance(
                &live.store,
                ROOT,
                &live.candidate,
                &live.acceptor(),
                &live.c4(),
                &live
            )
            .is_err(),
            "{pointer}"
        );
        assert!(live.store.names().is_empty(), "{pointer}");
    }
}

#[test]
fn suffix_stage_is_consumed_but_cannot_publish_seed_acceptance() {
    use crate::server::tenant_provisioning::no_reader_sources::SuffixLiveStage;
    let live = Live::new();
    let accepted = live.publish();
    let reference = live.candidate.archive_target.clone();
    let c4 = VerifiedCampaignC4::for_test(
        live.candidate.c4.foundation_digest.clone(),
        live.candidate.c4.binding_digest.clone(),
        live.c4().live_digest().clone(),
        live.candidate.wp_b1.artifact.clone(),
        C4Stage::SuffixLive(Box::new(SuffixLiveStage {
            operation_id: "operation".into(),
            attempt_id: "attempt".into(),
            fence: 1,
            reservation: reference,
        })),
    );
    assert!(
        verify(
            &accepted,
            &Invocation {
                binding: &live.candidate.binding
            },
            &c4,
            &live
        )
        .is_ok()
    );
    assert!(
        publish_acceptance(
            &live.store,
            ROOT,
            &live.candidate,
            &live.acceptor(),
            &c4,
            &live
        )
        .is_err()
    );
}

#[test]
fn concurrent_publishers_adopt_one_exact_acceptance() {
    let live = std::sync::Arc::new(Live::new());
    let arrived = std::sync::Arc::new(std::sync::Barrier::new(2));
    let released = std::sync::Arc::new(std::sync::Barrier::new(2));
    let pause_arrived = arrived.clone();
    let pause_released = released.clone();
    live.store.hook(
        crate::server::cloud_backup::fake::Op::Put,
        "/acceptances/",
        move || {
            pause_arrived.wait();
            pause_released.wait();
        },
    );
    let first = live.clone();
    let first = std::thread::spawn(move || first.publish());
    arrived.wait();
    let second = live.publish();
    released.wait();
    assert_eq!(first.join().unwrap(), second);
    assert_eq!(
        live.store
            .names()
            .iter()
            .filter(|name| name.contains("/acceptances/"))
            .count(),
        1
    );
}
