//! Decision 41 section 1.3: [`verify_wp_b1`] runs WP-B1's own pre-claim
//! verifier over a real approved ABSENT seed publication (`approved_publish`,
//! as the no-reader sources' tests build one) and binds the candidate's
//! WP-B1 evidence to that chain.

use super::*;
use crate::server::{
    authority::AuthorityStore,
    cloud_backup::{
        self as cloud, ObjectStore,
        fake::{Fault, Memory, Op},
        sha_hex,
    },
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, ArtifactRef, SemanticDigest,
    },
    tenant_provisioning::{guard, seed, seed::no_readers_authorization as b1},
};
use std::sync::Arc;

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const PREFIX: &str = "authority/";
const TARGET: &[u8] = br#"{"account":"vlitetarget","container":"vlite-archive","coordination_container":"vlite-coordination","prefix":"authority/"}"#;
/// WP-B1's ABSENT approval, canonical as WP-B1 writes it (fields in
/// declaration order). Its SHA-256 is the `configuration_sha256` that the
/// chain verifier returns and K3's plan binds.
const APPROVAL: &[u8] = br#"{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}"#;

struct Chain {
    meta: Arc<Memory>,
    sets: Sets,
    scope: Scope,
    evidence: EvidenceRef,
    _staging: tempfile::TempDir,
}

impl Chain {
    /// A seed genesis's approved ABSENT publication for [`TENANT`], with the
    /// candidate's WP-B1 evidence as the run actor retains it.
    fn new() -> Self {
        let meta = Arc::new(Memory::default());
        let sets = Sets::new(
            meta.clone(),
            Arc::new(Memory::default()),
            false,
            PREFIX.into(),
        );
        let authority = AuthorityStore::new(meta.clone(), PREFIX.into());
        let staging = tempfile::tempdir().unwrap();
        let config =
            seed::SeedConfig::new(3, seed::Encryption::None, br#"{"mode":"empty"}"#).unwrap();
        b1::approved_publish(
            &seed::bootstrap::Publish {
                authority: &authority,
                sets: &sets,
                guards: &guard::Guards::new(meta.clone(), PREFIX),
                policy: &cloud::fake::policy_capture(),
                installation: "installation",
                scope: "scope",
                staging: staging.path(),
                seed_id: &"a".repeat(32),
                config: &config,
            },
            &b1::AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
            TARGET,
        )
        .unwrap();
        let mut scope: Scope =
            serde_json::from_value(qualification::tests::candidate()["binding"]["scope"].clone())
                .unwrap();
        scope.tenant_id = TENANT.into();
        scope.installation_id = "installation".into();
        scope.scope_id = "scope".into();
        scope.lineage = authority.read().unwrap().record.lineage;
        let authorization = meta.raw(&leaf("no-readers-authorization.json")).unwrap();
        let evidence = retained(&authorization, Some(sha_hex(APPROVAL)));
        Self {
            meta,
            sets,
            scope,
            evidence,
            _staging: staging,
        }
    }

    fn verify(&self) -> Result<(), ApiError> {
        verify_wp_b1(&self.sets, &self.scope, TARGET, &self.evidence)
    }
}

fn leaf(name: &str) -> String {
    format!("{PREFIX}seed-origins/v1/{TENANT}/{name}")
}

/// The evidence store's copy of `bytes`, with its own name and revision,
/// never the chain object's.
fn retained(bytes: &[u8], approval: Option<String>) -> EvidenceRef {
    let digest = sha_hex(bytes);
    EvidenceRef {
        artifact: ArtifactRef {
            name: format!("objects/{digest}"),
            raw_sha256: digest,
            byte_length: bytes.len() as u64,
            media_type: "application/json".into(),
            retention_revision: "0x8DD0000000000001".into(),
        },
        semantic_digest: approval.map(|value| SemanticDigest {
            protocol: "vlite.wp-b1-approval/1".into(),
            value,
        }),
    }
}

/// A hex value of the same length that differs in its last digit.
fn other_hex(value: &str) -> String {
    let mut other = value[..value.len() - 1].to_owned();
    other.push(if value.ends_with('0') { '1' } else { '0' });
    other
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
fn wp_b1_accepts_the_authentic_chain_and_its_original_approval_digest() {
    let chain = Chain::new();
    let live = chain
        .meta
        .get(&leaf("no-readers-authorization.json"), 65_536)
        .unwrap();
    assert_ne!(
        chain.evidence.artifact.retention_revision, live.etag,
        "the retained copy's revision is its own"
    );
    chain
        .verify()
        .expect("the authentic chain qualifies its own authorization and approval digest");
}

#[test]
fn wp_b1_refuses_evidence_that_is_not_the_chain_authorization() {
    let chain = Chain::new();
    let intent = chain.meta.raw(&leaf("seed-intent.json")).unwrap();
    let mut changed = chain
        .meta
        .raw(&leaf("no-readers-authorization.json"))
        .unwrap();
    changed.push(b'\n');
    for (case, bytes) in [
        ("another chain object", intent),
        ("a changed copy", changed),
    ] {
        let evidence = retained(&bytes, Some(sha_hex(APPROVAL)));
        refused(
            verify_wp_b1(&chain.sets, &chain.scope, TARGET, &evidence),
            "WP-B1 evidence is not the seed origin's no-readers authorization",
            case,
        );
    }
}

#[test]
fn wp_b1_refuses_a_missing_relabelled_or_other_approval_digest() {
    let chain = Chain::new();
    let sorted = br#"{"mode":"absent","schema":"vlite.seed-no-readers-approval/1"}"#;
    let digest = |protocol: &str, value: String| {
        Some(SemanticDigest {
            protocol: protocol.into(),
            value,
        })
    };
    for (case, semantic_digest) in [
        ("missing", None),
        (
            "another label",
            digest("vlite.wp-b1-approval/2", sha_hex(APPROVAL)),
        ),
        (
            "a re-serialized approval",
            digest("vlite.wp-b1-approval/1", sha_hex(sorted)),
        ),
        (
            "the raw-byte digest",
            digest(
                "vlite.wp-b1-approval/1",
                chain.evidence.artifact.raw_sha256.clone(),
            ),
        ),
    ] {
        let evidence = EvidenceRef {
            semantic_digest,
            ..chain.evidence.clone()
        };
        refused(
            verify_wp_b1(&chain.sets, &chain.scope, TARGET, &evidence),
            "WP-B1 approval digest is not the seed origin's",
            case,
        );
    }
}

#[test]
fn wp_b1_refuses_a_scope_or_target_the_chain_does_not_bind() {
    let chain = Chain::new();
    for case in ["tenant", "installation", "scope", "lineage"] {
        let mut scope = chain.scope.clone();
        match case {
            "tenant" => scope.tenant_id = other_hex(&scope.tenant_id),
            "installation" => scope.installation_id = "another-installation".into(),
            "scope" => scope.scope_id = "another-scope".into(),
            _ => scope.lineage = other_hex(&scope.lineage),
        }
        refused(
            verify_wp_b1(&chain.sets, &scope, TARGET, &chain.evidence),
            "WP-B1 seed-origin chain refused",
            case,
        );
    }
    // The same target re-serialized: the file's exact bytes are the identity.
    let spaced = br#"{"account": "vlitetarget", "container": "vlite-archive", "coordination_container": "vlite-coordination", "prefix": "authority/"}"#;
    refused(
        verify_wp_b1(&chain.sets, &chain.scope, spaced, &chain.evidence),
        "WP-B1 seed-origin chain refused",
        "re-serialized target",
    );
}

#[test]
fn wp_b1_rereads_the_chain_on_every_call() {
    let chain = Chain::new();
    chain.verify().unwrap();
    chain.meta.set_raw(&leaf("seed-intent.json"), b"{}");
    refused(
        chain.verify(),
        "WP-B1 seed-origin chain refused",
        "a changed seed intent",
    );
    let chain = Chain::new();
    chain.verify().unwrap();
    chain.meta.remove(&leaf("seed-publish-receipt.json"));
    refused(
        chain.verify(),
        "WP-B1 seed-origin chain refused",
        "a vanished publish receipt",
    );
}

#[test]
fn wp_b1_an_unreadable_chain_is_qualification_missing_not_a_store_status() {
    for fault in [Fault::Before, Fault::Refuse] {
        let chain = Chain::new();
        chain
            .meta
            .fault(Op::Get, "no-readers-authorization.json", fault, 0, 1);
        refused(
            chain.verify(),
            "WP-B1 seed-origin chain refused",
            &format!("{fault:?}"),
        );
    }
}
