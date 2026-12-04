//! Decision 38 item 3c: the scaffold's frozen names and wire fields, and its
//! refusals, which have no effect.

use serde_json::{Value, json};

use super::*;
use crate::server::{cloud_backup::fake::Memory, image_quarantine::MeasurementProfile};

const PREFIX: &str = "vlite/prod/";
const NONCE: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_764_720_000_000;

fn context() -> Context {
    Context {
        writer_profile: "disposable-v1".into(),
        incarnation: "0123456789abcdef".into(),
        scope: "tenant-a".into(),
        lineage: "00000000000000aa".into(),
        store_prefix: PREFIX.into(),
        measurement: Some(MeasurementProfile {
            measurement_profile_id: "s2-fixture.1".into(),
            capacity_profile_digest: "c".repeat(64),
        }),
    }
}

fn expected() -> Expected {
    Expected {
        revision: "b".repeat(32),
        etag: "\"0x8DCAFE\"".into(),
        base: BaseRef {
            set_id: "20261202T000000Z-0123456789abcdef".into(),
            epoch: 1,
            sequence: 4,
            manifest_sha256: "c".repeat(64),
        },
    }
}

fn provenance() -> Provenance {
    Provenance {
        process: Process::Linux {
            pid: 4242,
            start_ticks: 987_654,
            boot_id: "6f1d2c3b-4a59-4e8f-9a7b-0c1d2e3f4a5b".into(),
        },
        replica: Some("vlite--rev1-5d8f7c9b6-abcde".into()),
        binary_sha256: "e".repeat(64),
    }
}

fn draft() -> MemberDraft {
    MemberDraft {
        nonce: NONCE.into(),
        context: context(),
        volume: "f".repeat(32),
        provenance: provenance(),
        expected: expected(),
        registered_unix_ms: NOW,
    }
}

fn member() -> Member {
    let provenance = provenance();
    Member {
        schema: MEMBER_SCHEMA.into(),
        seq: 2,
        prior: Some("a".repeat(64)),
        epoch: 2,
        nonce: NONCE.into(),
        operation_id: format!("start-{NONCE}"),
        child: format!("a-{NONCE}"),
        context: context(),
        volume: "f".repeat(32),
        replica: provenance.replica,
        process: provenance.process,
        binary_sha256: provenance.binary_sha256,
        expected: expected(),
        registered_unix_ms: NOW,
    }
}

fn seal() -> Seal {
    Seal {
        operation_id: "op-0123456789abcdef".into(),
        lifecycle_generation: 3,
        fence: 7,
        transfer_digest: "d".repeat(64),
        successor_epoch: 3,
        sealed_unix_ms: NOW,
    }
}

fn head() -> Head {
    Head {
        schema: HEAD_SCHEMA.into(),
        epoch: 2,
        tip: Some("a".repeat(64)),
        count: 2,
        seal: Some(seal()),
    }
}

fn claim_request() -> ClaimRequest {
    ClaimRequest {
        schema: crate::server::writer_authority::image::history::CLAIM_REQUEST_SCHEMA.into(),
        operation_id: format!("start-{NONCE}"),
        nonce: NONCE.into(),
        epoch: 2,
        revision: "b".repeat(32),
        etag: "\"0x8DCAFE\"".into(),
        requested_unix_ms: NOW,
    }
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect()
}

/// Encodes `value`, checks its exact field names, decodes it back unchanged
/// and refuses it with one unknown field added.
fn frozen<T>(value: &T, fields: &[&str])
where
    T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let encoded = serde_json::to_value(value).unwrap();
    let mut names = keys(&encoded);
    names.sort_unstable();
    let mut want = fields.to_vec();
    want.sort_unstable();
    assert_eq!(names, want);
    assert_eq!(
        &serde_json::from_value::<T>(encoded.clone()).unwrap(),
        value
    );
    let mut extra = encoded;
    extra["unknown"] = json!(1);
    let refused = serde_json::from_value::<T>(extra).unwrap_err().to_string();
    assert!(refused.contains("unknown field"), "{refused}");
}

#[test]
fn the_ledger_names_are_frozen_under_the_epochs_attempt_objects() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let epoch = "vlite/prod/writer-attempts/v1/e-00000000000000000002/members";
    assert_eq!(membership.epoch(), 2);
    assert_eq!(membership.head_name(), format!("{epoch}/head.json"));
    assert_eq!(
        membership.member_name(1),
        format!("{epoch}/00000000000000000001.json")
    );
    assert_eq!(
        membership.member_name(u64::MAX),
        format!("{epoch}/18446744073709551615.json")
    );
    assert_eq!(
        membership.claim_name(NONCE),
        format!("{epoch}/{NONCE}.claim.json")
    );
    let bare = Membership::open(&memory, "", 7).unwrap();
    assert_eq!(
        bare.head_name(),
        "writer-attempts/v1/e-00000000000000000007/members/head.json"
    );
    for (prefix, epoch) in [(PREFIX, 0), ("vlite/prod", 2)] {
        let refused = Membership::open(&memory, prefix, epoch).err().unwrap();
        assert!(refused.starts_with("internal_error: "), "{refused}");
    }
}

#[test]
fn the_wire_fields_are_frozen_and_refuse_unknown_fields() {
    let member = member();
    frozen(
        &member,
        &[
            "schema",
            "seq",
            "prior",
            "epoch",
            "nonce",
            "operation_id",
            "child",
            "context",
            "volume",
            "replica",
            "process",
            "binary_sha256",
            "expected",
            "registered_unix_ms",
        ],
    );
    frozen(&member.expected, &["revision", "etag", "base"]);
    frozen(&head(), &["schema", "epoch", "tip", "count", "seal"]);
    frozen(
        &seal(),
        &[
            "operation_id",
            "lifecycle_generation",
            "fence",
            "transfer_digest",
            "successor_epoch",
            "sealed_unix_ms",
        ],
    );
    assert_eq!(MEMBER_SCHEMA, "vlite.writer-attempt-member/1");
    assert_eq!(HEAD_SCHEMA, "vlite.writer-attempt-membership/1");
    assert_eq!(REGISTER_RETRIES, 8);
}

struct Accepting;

impl MembershipOwnership for Accepting {
    fn check(&self, _: &Seal) -> Evidence<()> {
        Ok(())
    }
}

#[test]
fn every_method_refuses_with_no_effect_until_it_is_wired() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let unavailable = |error: String| {
        assert!(
            error.starts_with("writer_authority_unavailable: ")
                && error.contains("membership unwired"),
            "{error}"
        );
    };
    unavailable(membership.register(draft()).unwrap_err());
    unavailable(membership.request_claim(&claim_request()).unwrap_err());
    let pending = |unknown: Unknown| {
        assert!(
            matches!(unknown, Unknown::Missing(why) if why.contains("membership unwired")),
            "{unknown:?}"
        );
    };
    pending(membership.seal(seal(), &Accepting).unwrap_err());
    let roster = SealedRoster {
        epoch: 2,
        seal: seal(),
        revision: "\"0x1\"".into(),
        inventory: "a".repeat(64),
        members: vec![member()],
    };
    pending(membership.sealed().unwrap_err());
    pending(membership.member(&roster, NONCE).unwrap_err());
    pending(membership.lookup(NONCE).unwrap_err());
    assert_eq!(memory.names(), Vec::<String>::new());
}

#[test]
fn a_start_in_a_sealed_epoch_has_its_own_conflict_code() {
    let refused = sealed_refusal(2);
    assert!(
        refused.starts_with("writer_image_membership_sealed: ") && refused.contains("epoch 2"),
        "{refused}"
    );
}
