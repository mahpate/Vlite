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

fn other() -> MemberDraft {
    MemberDraft {
        nonce: "fedcba9876543210fedcba9876543210".into(),
        ..draft()
    }
}

fn unavailable(error: String) {
    assert!(
        error.starts_with("writer_authority_unavailable: "),
        "{error}"
    );
}

#[test]
fn register_lookup_claim_seal_and_restart_resolver() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    assert!(matches!(membership.sealed(), Err(Unknown::Missing(_))));
    let first = membership.register(draft()).expect("register happy path");
    assert_eq!((first.seq, first.prior.clone()), (1, None));
    assert_eq!(membership.lookup(NONCE), Ok((first.clone(), None)));
    let claim = claim_request();
    membership.request_claim(&claim).expect("publish claim");
    membership.request_claim(&claim).expect("identical claim");
    assert_eq!(membership.lookup(NONCE), Ok((first.clone(), Some(claim))));
    let second = membership.register(other()).unwrap();
    let roster = membership.seal(seal(), &Accepting).expect("seal roster");
    assert_eq!(roster.members, vec![first.clone(), second]);
    let restarted = Membership::open(&memory, PREFIX, 2).unwrap();
    assert_eq!(restarted.sealed(), Ok(roster.clone()));
    assert_eq!(restarted.member(&roster, NONCE), Ok(first));
}

#[test]
fn sealed_registration_refuses_without_writing_any_object() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let roster = membership.seal(seal(), &Accepting).unwrap();
    assert!(roster.members.is_empty());
    assert_eq!(roster.inventory, crate::server::cloud_backup::sha_hex(b""));
    let before = memory.names();
    let bytes = memory.raw(&membership.head_name());
    assert_eq!(membership.register(draft()), Err(sealed_refusal(2)));
    assert_eq!(memory.names(), before);
    assert_eq!(memory.raw(&membership.head_name()), bytes);
}

#[test]
fn lost_create_and_head_replies_are_settled() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    for leaf in ["00000000000000000001.json", "head.json"] {
        let memory = Memory::default();
        let membership = Membership::open(&memory, PREFIX, 2).unwrap();
        memory.fault(Op::Put, leaf, Fault::After, 0, 1);
        assert_eq!(
            membership.register(draft()).expect("settle lost reply").seq,
            1
        );
        assert_eq!(
            membership.seal(seal(), &Accepting).unwrap().members.len(),
            1
        );
    }
}

fn unlinked(memory: &Memory, membership: &Membership<'_>, draft: MemberDraft) -> Member {
    let member = Member {
        schema: MEMBER_SCHEMA.into(),
        seq: 1,
        prior: None,
        epoch: 2,
        operation_id: format!("start-{}", draft.nonce),
        child: format!("a-{}", draft.nonce),
        nonce: draft.nonce,
        context: draft.context,
        volume: draft.volume,
        replica: draft.provenance.replica,
        process: draft.provenance.process,
        binary_sha256: draft.provenance.binary_sha256,
        expected: draft.expected,
        registered_unix_ms: draft.registered_unix_ms,
    };
    memory.set_raw(
        &membership.member_name(1),
        &serde_json::to_vec(&member).unwrap(),
    );
    member
}

#[test]
fn crashed_creator_is_linked_first_but_unlinked_is_not_lookup_or_sealed_membership() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let first = unlinked(&memory, &membership, draft());
    assert!(matches!(membership.lookup(NONCE), Err(Unknown::Missing(_))));
    unavailable(membership.request_claim(&claim_request()).unwrap_err());
    assert!(memory.raw(&membership.claim_name(NONCE)).is_none());
    assert_eq!(membership.register(other()).unwrap().seq, 2);
    assert_eq!(
        membership.seal(seal(), &Accepting).unwrap().members[0],
        first
    );

    let empty = Memory::default();
    let membership = Membership::open(&empty, PREFIX, 2).unwrap();
    unlinked(&empty, &membership, draft());
    assert!(
        membership
            .seal(seal(), &Accepting)
            .unwrap()
            .members
            .is_empty()
    );
}

#[test]
fn racing_creators_link_both_with_dense_sequences() {
    use crate::server::cloud_backup::fake::Op;
    let memory = std::sync::Arc::new(Memory::default());
    let membership = Membership::open(memory.as_ref(), PREFIX, 2).unwrap();
    let contender = memory.clone();
    memory.hook(Op::Put, "00000000000000000001.json", move || {
        Membership::open(contender.as_ref(), PREFIX, 2)
            .unwrap()
            .register(other())
            .unwrap();
    });
    assert_eq!(membership.register(draft()).unwrap().seq, 2);
    let roster = membership.seal(seal(), &Accepting).unwrap();
    assert_eq!(
        roster.members.iter().map(|m| m.seq).collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(roster.members[0].nonce, other().nonce);
    assert_eq!(roster.members[1].nonce, NONCE);
}

#[test]
fn eight_head_conflicts_exhaust_registration_budget() {
    use crate::server::cloud_backup::{Cond, fake::Op};
    fn conflict(memory: std::sync::Arc<Memory>, remaining: usize) {
        let captured = memory.clone();
        memory.hook(Op::Put, "head.json", move || {
            let membership = Membership::open(captured.as_ref(), PREFIX, 2).unwrap();
            let bytes = serde_json::to_vec(&Head {
                schema: HEAD_SCHEMA.into(),
                epoch: 2,
                tip: None,
                count: 0,
                seal: None,
            })
            .unwrap();
            captured.set_raw(&membership.head_name(), &bytes);
            if remaining > 1 {
                conflict(captured, remaining - 1);
            }
        });
    }
    let memory = std::sync::Arc::new(Memory::default());
    let membership = Membership::open(memory.as_ref(), PREFIX, 2).unwrap();
    let initial = Head {
        schema: HEAD_SCHEMA.into(),
        epoch: 2,
        tip: None,
        count: 0,
        seal: None,
    };
    memory
        .put(
            &membership.head_name(),
            &serde_json::to_vec(&initial).unwrap(),
            Cond::Create,
        )
        .unwrap();
    conflict(memory.clone(), 8);
    unavailable(
        membership
            .register(draft())
            .expect_err("eight conflicts must refuse"),
    );
    assert_eq!(
        membership.lookup(NONCE),
        Err(Unknown::Missing("membership nonce"))
    );
}

#[test]
fn every_register_seal_interleaving_is_included_or_refused() {
    for step in 0..12 {
        let memory = std::sync::Arc::new(Memory::default());
        let captured = memory.clone();
        let sealed = std::sync::Arc::new(std::sync::Mutex::new(None));
        let captured_seal = sealed.clone();
        memory.hook_nth(step, move || {
            *captured_seal.lock().unwrap() = Some(
                Membership::open(captured.as_ref(), PREFIX, 2)
                    .unwrap()
                    .seal(seal(), &Accepting)
                    .unwrap(),
            );
        });
        let membership = Membership::open(memory.as_ref(), PREFIX, 2).unwrap();
        let start = membership.register(draft());
        memory.disarm_nth();
        let roster = sealed
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| membership.seal(seal(), &Accepting).unwrap());
        assert_eq!(
            membership.sealed(),
            Ok(roster.clone()),
            "terminal head at step {step}"
        );
        match start {
            Ok(member) => assert!(roster.members.contains(&member), "step {step}"),
            Err(error) => assert_eq!(error, sealed_refusal(2), "step {step}"),
        }
    }
}

#[test]
fn seal_identity_fence_generation_successor_and_custody_are_checked() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    membership.register(draft()).unwrap();
    let roster = membership.seal(seal(), &Accepting).unwrap();
    let mut takeover = seal();
    takeover.fence += 1;
    takeover.lifecycle_generation += 1;
    assert_eq!(membership.seal(takeover, &Accepting), Ok(roster));
    for field in 0..5 {
        let mut wrong = seal();
        match field {
            0 => wrong.operation_id.push('x'),
            1 => wrong.transfer_digest = "a".repeat(64),
            2 => wrong.fence -= 1,
            3 => wrong.lifecycle_generation -= 1,
            _ => wrong.successor_epoch += 1,
        }
        assert!(membership.seal(wrong, &Accepting).is_err(), "field {field}");
    }
    struct Refusing;
    impl MembershipOwnership for Refusing {
        fn check(&self, _: &Seal) -> Evidence<()> {
            Err(Unknown::Capacity)
        }
    }
    assert_eq!(membership.seal(seal(), &Refusing), Err(Unknown::Capacity));
    let empty = Memory::default();
    let membership = Membership::open(&empty, PREFIX, 2).unwrap();
    let mut wrong = seal();
    wrong.successor_epoch = 4;
    assert!(matches!(
        membership.seal(wrong, &Accepting),
        Err(Unknown::Invalid(_))
    ));
    assert!(empty.names().is_empty());
}

fn install(memory: &Memory, membership: &Membership<'_>, members: &[Value]) {
    let mut prior = None;
    for (index, value) in members.iter().enumerate() {
        let mut value = value.clone();
        if value.get("prior").is_none() {
            value["prior"] = json!(prior);
        }
        let bytes = serde_json::to_vec(&value).unwrap();
        memory.set_raw(&membership.member_name(index as u64 + 1), &bytes);
        prior = Some(crate::server::cloud_backup::sha_hex(&bytes));
    }
    memory.set_raw(
        &membership.head_name(),
        &serde_json::to_vec(&Head {
            schema: HEAD_SCHEMA.into(),
            epoch: 2,
            tip: prior,
            count: members.len() as u64,
            seal: Some(seal()),
        })
        .unwrap(),
    );
}

#[test]
fn sealed_verifies_every_link_identity_context_and_strict_codec() {
    for corruption in 0..12 {
        let memory = Memory::default();
        let membership = Membership::open(&memory, PREFIX, 2).unwrap();
        let mut first = serde_json::to_value(member()).unwrap();
        first["seq"] = json!(1);
        first["prior"] = Value::Null;
        let mut second = first.clone();
        second["seq"] = json!(2);
        second["nonce"] = json!(other().nonce);
        second["operation_id"] = json!(format!("start-{}", other().nonce));
        second["child"] = json!(format!("a-{}", other().nonce));
        second.as_object_mut().unwrap().remove("prior");
        match corruption {
            0 => {
                second["prior"] = json!("f".repeat(64));
            }
            1 => {
                second["seq"] = json!(3);
            }
            2 => {
                second["nonce"] = first["nonce"].clone();
                second["operation_id"] = first["operation_id"].clone();
                second["child"] = first["child"].clone();
                second["volume"] = json!("a-different-volume");
            }
            3 => {
                second["epoch"] = json!(3);
            }
            4 => {
                second["unknown"] = json!(true);
            }
            5 => {
                second["replica"] = json!("x".repeat(MAX_OBJECT_BYTES as usize));
            }
            6 => {
                second["context"]["scope"] = json!("another");
            }
            7 => {
                second["context"]["incarnation"] = json!("");
            }
            8 => {
                first["prior"] = json!("a".repeat(64));
            }
            9 => {
                second["child"] = first["child"].clone();
            }
            10 => {
                second["schema"] = json!("future/2");
            }
            _ => {
                second["nonce"] = json!("UPPERCASE");
            }
        }
        install(&memory, &membership, &[first, second]);
        assert!(
            matches!(membership.sealed(), Err(Unknown::Invalid(_))),
            "corruption {corruption}: {:?}",
            membership.sealed()
        );
    }
}

#[test]
fn missing_link_is_invalid_store_fault_is_unreadable_and_member_digest_is_rechecked() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    membership.register(draft()).unwrap();
    let roster = membership.seal(seal(), &Accepting).unwrap();
    memory.fault(Op::Get, "00000000000000000001.json", Fault::Before, 0, 1);
    assert!(matches!(membership.sealed(), Err(Unknown::Unreadable(_))));
    let name = membership.member_name(1);
    let mut same_decoding = memory.raw(&name).unwrap();
    same_decoding.push(b' ');
    memory.set_raw(&name, &same_decoding);
    assert!(matches!(
        membership.member(&roster, NONCE),
        Err(Unknown::Invalid(_))
    ));
    memory.remove(&name);
    assert!(matches!(membership.sealed(), Err(Unknown::Invalid(_))));
}

#[test]
fn conflicting_claim_bytes_are_never_overwritten_and_mismatches_are_invalid() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    membership.register(draft()).unwrap();
    memory.fault(Op::Put, ".claim.json", Fault::After, 0, 1);
    membership.request_claim(&claim_request()).unwrap();
    let name = membership.claim_name(NONCE);
    let original = memory.raw(&name).unwrap();
    let mut different = claim_request();
    different.requested_unix_ms += 1;
    let error = membership.request_claim(&different).unwrap_err();
    assert!(error.starts_with("writer_image_attempt_exists:"), "{error}");
    assert_eq!(memory.raw(&name).unwrap(), original);
    different.etag.push('x');
    memory.set_raw(&name, &serde_json::to_vec(&different).unwrap());
    assert!(matches!(membership.lookup(NONCE), Err(Unknown::Invalid(_))));
    unavailable(membership.request_claim(&different).unwrap_err());
    memory.set_raw(&name, b"not a claim request");
    let error = membership.request_claim(&claim_request()).unwrap_err();
    assert!(error.starts_with("writer_image_attempt_exists:"), "{error}");
    assert_eq!(memory.raw(&name).unwrap(), b"not a claim request");
}

#[test]
fn malformed_head_and_unlinked_member_refuse_before_a_head_effect() {
    for corruption in 0..6 {
        let memory = Memory::default();
        let membership = Membership::open(&memory, PREFIX, 2).unwrap();
        let mut candidate = serde_json::to_value(unlinked(&memory, &membership, other())).unwrap();
        match corruption {
            0 => candidate["prior"] = json!("a".repeat(64)),
            1 => candidate["seq"] = json!(2),
            2 => candidate["epoch"] = json!(3),
            3 => candidate["schema"] = json!("future/2"),
            4 => candidate["unknown"] = json!(1),
            _ => candidate["context"]["scope"] = json!("another"),
        };
        memory.set_raw(
            &membership.member_name(1),
            &serde_json::to_vec(&candidate).unwrap(),
        );
        unavailable(membership.register(draft()).unwrap_err());
        assert!(memory.raw(&membership.head_name()).is_none());
    }
    for corruption in 0..5 {
        let memory = Memory::default();
        let membership = Membership::open(&memory, PREFIX, 2).unwrap();
        let mut value = serde_json::to_value(head()).unwrap();
        match corruption {
            0 => value["schema"] = json!("future/2"),
            1 => value["count"] = json!(MAX_MEMBERS + 1),
            2 => value["tip"] = Value::Null,
            3 => value["unknown"] = json!(1),
            _ => value["epoch"] = json!(3),
        };
        memory.set_raw(
            &membership.head_name(),
            &serde_json::to_vec(&value).unwrap(),
        );
        assert!(matches!(membership.sealed(), Err(Unknown::Invalid(_))));
        unavailable(membership.register(draft()).unwrap_err());
        assert_eq!(memory.names().len(), 1);
    }
}

#[test]
fn full_chain_and_invalid_draft_refuse_without_new_objects() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let mut invalid = draft();
    invalid.nonce.push('x');
    unavailable(membership.register(invalid).unwrap_err());
    assert!(memory.names().is_empty());
    let full = Head {
        schema: HEAD_SCHEMA.into(),
        epoch: 2,
        tip: Some("a".repeat(64)),
        count: MAX_MEMBERS,
        seal: None,
    };
    memory.set_raw(&membership.head_name(), &serde_json::to_vec(&full).unwrap());
    unavailable(membership.register(draft()).unwrap_err());
    assert_eq!(memory.names().len(), 1);
}

#[test]
fn seal_lost_reply_is_settled_and_retries_are_bounded() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    memory.fault(Op::Put, "head.json", Fault::After, 0, 1);
    assert!(membership.seal(seal(), &Accepting).is_ok());
    let empty = Memory::default();
    let membership = Membership::open(&empty, PREFIX, 2).unwrap();
    empty.fault(Op::Put, "head.json", Fault::Before, 0, REGISTER_RETRIES);
    assert_eq!(membership.seal(seal(), &Accepting), Err(Unknown::Changed));
    assert!(empty.names().is_empty());
}

#[test]
fn claim_unknown_and_oversized_objects_fail_closed() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    membership.register(draft()).unwrap();
    memory.fault(Op::Put, ".claim.json", Fault::Before, 0, 1);
    unavailable(membership.request_claim(&claim_request()).unwrap_err());
    memory.set_raw(
        &membership.claim_name(NONCE),
        &vec![b' '; MAX_OBJECT_BYTES as usize + 1],
    );
    assert!(matches!(membership.lookup(NONCE), Err(Unknown::Invalid(_))));
    memory.set_raw(
        &membership.head_name(),
        &vec![b' '; MAX_OBJECT_BYTES as usize + 1],
    );
    assert!(matches!(membership.sealed(), Err(Unknown::Invalid(_))));
}

#[test]
fn lost_head_reply_is_settled_even_if_a_successor_links_and_seals_first() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = std::sync::Arc::new(Memory::default());
    let membership = Membership::open(memory.as_ref(), PREFIX, 2).unwrap();
    memory.fault(Op::Put, "head.json", Fault::After, 0, 1);
    let captured = memory.clone();
    // Head read, chain member create, head CAS, then the settlement read.
    memory.hook_nth(3, move || {
        let membership = Membership::open(captured.as_ref(), PREFIX, 2).unwrap();
        membership.register(other()).unwrap();
        membership.seal(seal(), &Accepting).unwrap();
    });
    let member = membership.register(draft()).unwrap();
    assert_eq!(member.seq, 1);
    assert_eq!(membership.sealed().unwrap().members.len(), 2);
}

#[test]
fn a_start_in_a_sealed_epoch_has_its_own_conflict_code() {
    let refused = sealed_refusal(2);
    assert!(
        refused.starts_with("writer_image_membership_sealed: ") && refused.contains("epoch 2"),
        "{refused}"
    );
}

/// Binding 1: the seal re-checks its custody immediately before its head
/// write, so an owner that loses custody after the first check writes
/// nothing and the epoch stays open (S2 owner mutant MO2).
#[test]
fn a_seal_that_loses_custody_before_its_head_write_writes_nothing() {
    struct LostAfterFirst(std::sync::atomic::AtomicUsize);
    impl MembershipOwnership for LostAfterFirst {
        fn check(&self, _: &Seal) -> Evidence<()> {
            if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Ok(())
            } else {
                Err(Unknown::Changed)
            }
        }
    }
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    membership.register(draft()).unwrap();
    let names = memory.names();
    let head = memory.raw(&membership.head_name());
    assert_eq!(
        membership.seal(seal(), &LostAfterFirst(0.into())),
        Err(Unknown::Changed)
    );
    assert_eq!(memory.names(), names);
    assert_eq!(memory.raw(&membership.head_name()), head);
    assert!(matches!(membership.sealed(), Err(Unknown::Missing(_))));
    assert!(membership.register(other()).is_ok(), "the epoch stays open");
}

/// A start whose context names another incarnation, scope, lineage or store
/// prefix than the epoch's chain refuses before it creates its member, so
/// the chain stays walkable (S2 owner mutant MO3).
#[test]
fn a_registration_from_another_context_family_refuses_and_writes_nothing() {
    for field in ["incarnation", "scope", "lineage", "store_prefix"] {
        let memory = Memory::default();
        let membership = Membership::open(&memory, PREFIX, 2).unwrap();
        let first = membership.register(draft()).unwrap();
        let mut foreign = other();
        match field {
            "incarnation" => foreign.context.incarnation = "fedcba9876543210".into(),
            "scope" => foreign.context.scope = "tenant-b".into(),
            "lineage" => foreign.context.lineage = "00000000000000bb".into(),
            _ => foreign.context.store_prefix = "vlite/other/".into(),
        }
        let names = memory.names();
        unavailable(membership.register(foreign).unwrap_err());
        assert_eq!(memory.names(), names, "{field}");
        assert_eq!(membership.lookup(NONCE), Ok((first, None)), "{field}");
    }
}
/// An unlinked object that reuses a linked member's nonce is never linked:
/// the registration refuses before any head effect, and the chain stays
/// walkable (S2 owner mutant MO4).
#[test]
fn an_unlinked_duplicate_of_a_linked_nonce_is_never_linked() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let first = membership.register(draft()).unwrap();
    let head = memory.raw(&membership.head_name()).unwrap();
    let mut duplicate = first.clone();
    duplicate.seq = 2;
    duplicate.prior = serde_json::from_slice::<Head>(&head).unwrap().tip;
    duplicate.volume = "e".repeat(32);
    memory.set_raw(
        &membership.member_name(2),
        &serde_json::to_vec(&duplicate).unwrap(),
    );
    unavailable(membership.register(other()).unwrap_err());
    assert_eq!(memory.raw(&membership.head_name()), Some(head));
    assert_eq!(membership.lookup(NONCE), Ok((first, None)));
}
/// An unlinked object whose `prior` is not the head's tip is never linked:
/// the registration refuses before any head effect, and the chain stays
/// walkable (S2 owner mutant MO5).
#[test]
fn an_unlinked_member_with_a_wrong_prior_is_never_linked() {
    let memory = Memory::default();
    let membership = Membership::open(&memory, PREFIX, 2).unwrap();
    let first = membership.register(draft()).unwrap();
    let head = memory.raw(&membership.head_name()).unwrap();
    let nonce = "11".repeat(16);
    let stray = Member {
        seq: 2,
        prior: Some("a".repeat(64)),
        operation_id: format!("start-{nonce}"),
        child: format!("a-{nonce}"),
        nonce,
        ..first.clone()
    };
    memory.set_raw(
        &membership.member_name(2),
        &serde_json::to_vec(&stray).unwrap(),
    );
    unavailable(membership.register(other()).unwrap_err());
    assert_eq!(memory.raw(&membership.head_name()), Some(head));
    assert_eq!(membership.lookup(NONCE), Ok((first, None)));
}

/// A valid capacity file, for decision 41's capacity records (P2a).
fn capacity_file() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.writer-image-capacity/1",
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "s2-fixture.1",
        "measurement_sha256": "d".repeat(64),
        "platform": {
            "os": "linux", "architecture": "x86_64", "filesystem": "ext4",
            "binary_sha256": "e".repeat(64)
        },
        "budget_bytes": 1_000_000_000u64,
        "overhead_bytes": 2_097_152u64,
        "free_reserve_bytes": 1024u64,
        "restore_envelope": {
            "max_database_bytes": 11, "max_bundle_bytes": 13,
            "max_replay_segment_bytes": 7, "max_restored_bytes": 23,
            "additional_peak_bytes": 67_108_913u64, "additional_peak_inodes": 19
        }
    }))
    .unwrap()
}

/// Epoch 2's membership with a member whose measurement is `profile` over
/// [`capacity_file`]'s bytes, and the capacity record its start publishes.
fn capacity_member<'a>(
    memory: &'a Memory,
    profile: &str,
) -> (Membership<'a>, Member, ClaimCapacity) {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let file = capacity_file();
    let membership = Membership::open(memory, PREFIX, 2).unwrap();
    let mut draft = draft();
    draft.context.measurement = Some(MeasurementProfile {
        measurement_profile_id: profile.into(),
        capacity_profile_digest: sha_hex(&file),
    });
    let member = membership.register(draft).unwrap();
    let record = ClaimCapacity {
        schema: CLAIM_CAPACITY_SCHEMA.into(),
        epoch: 2,
        nonce: NONCE.into(),
        volume: member.volume.clone(),
        capacity_file_sha256: sha_hex(&file),
        capacity_file: BASE64_STANDARD.encode(&file),
        sample: CapacitySample {
            writer_profile: "disposable-v1".into(),
            volume: member.volume.clone(),
            used: 4096,
            reserved: 0,
            overhead: 2_097_152,
            budget: 1_000_000_000,
            available_bytes: 8_000_000_000,
            available_inodes: 1000,
            reserved_inodes: 0,
            free_reserve: 1024,
            revision: 3,
            measurement: member.context.measurement.clone(),
        },
        sampled_unix_ms: NOW,
    };
    (membership, member, record)
}

/// Decision 41 (P2a): the capacity record's name, beside its claim request,
/// and its wire fields.
#[test]
fn the_capacity_record_is_frozen_beside_its_claim_request() {
    let memory = Memory::default();
    let (membership, _, record) = capacity_member(&memory, "s2-fixture.1");
    assert_eq!(
        membership.capacity_name(NONCE),
        format!(
            "vlite/prod/writer-attempts/v1/e-00000000000000000002/members/{NONCE}.capacity.json"
        )
    );
    frozen(
        &record,
        &[
            "schema",
            "epoch",
            "nonce",
            "volume",
            "capacity_file_sha256",
            "capacity_file",
            "sample",
            "sampled_unix_ms",
        ],
    );
}

/// Decision 41 (P2a): a linked member's capacity record is absent until it
/// is published, create-only with exactly its bytes; it then reads back
/// verified against the member, and publishing it again changes nothing.
#[test]
fn a_capacity_record_is_published_once_and_read_back_against_its_member() {
    let memory = Memory::default();
    let (membership, member, record) = capacity_member(&memory, "s2-fixture.1");
    let name = membership.capacity_name(NONCE);
    assert_eq!(membership.capacity(&member), Ok(None));
    membership.publish_capacity(&record).unwrap();
    let bytes = serde_json::to_vec(&record).unwrap();
    assert_eq!(memory.raw(&name), Some(bytes.clone()));
    assert_eq!(membership.capacity(&member), Ok(Some(record.clone())));
    membership.publish_capacity(&record).unwrap();
    assert_eq!(memory.raw(&name), Some(bytes));
}

/// Decision 41 (P2a): a capacity record that disagrees with its member, or
/// whose bytes are not the capacity file its digest names, is refused (503)
/// with nothing written; the same record found in the store fails the
/// reader.
#[test]
fn a_capacity_record_that_disagrees_with_its_member_is_refused() {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let other_file = {
        let mut value: Value = serde_json::from_slice(&capacity_file()).unwrap();
        value["budget_bytes"] = json!(999_999_999u64);
        serde_json::to_vec(&value).unwrap()
    };
    type Edit = Box<dyn Fn(&mut ClaimCapacity)>;
    let cases: Vec<(&str, &str, Edit)> = vec![
        ("schema", "s2-fixture.1", Box::new(|r| r.schema.push('2'))),
        ("epoch", "s2-fixture.1", Box::new(|r| r.epoch = 3)),
        (
            "nonce",
            "s2-fixture.1",
            Box::new(|r| r.nonce = "1".repeat(32)),
        ),
        (
            "volume",
            "s2-fixture.1",
            Box::new(|r| {
                r.volume = "0".repeat(32);
                r.sample.volume = "0".repeat(32);
            }),
        ),
        (
            "sample volume",
            "s2-fixture.1",
            Box::new(|r| r.sample.volume = "0".repeat(32)),
        ),
        (
            "profile",
            "s2-fixture.1",
            Box::new(|r| r.sample.writer_profile = "legacy".into()),
        ),
        (
            "no measurement",
            "s2-fixture.1",
            Box::new(|r| r.sample.measurement = None),
        ),
        (
            "digest",
            "s2-fixture.1",
            Box::new(|r| r.capacity_file_sha256 = "0".repeat(64)),
        ),
        (
            "bytes",
            "s2-fixture.1",
            Box::new(move |r| r.capacity_file = BASE64_STANDARD.encode(&other_file)),
        ),
        (
            "base64",
            "s2-fixture.1",
            Box::new(|r| r.capacity_file = "not base64".into()),
        ),
        ("time", "s2-fixture.1", Box::new(|r| r.sampled_unix_ms = 0)),
        ("budget", "s2-fixture.1", Box::new(|r| r.sample.budget += 1)),
        (
            "overhead",
            "s2-fixture.1",
            Box::new(|r| r.sample.overhead += 1),
        ),
        (
            "free reserve",
            "s2-fixture.1",
            Box::new(|r| r.sample.free_reserve += 1),
        ),
        ("file profile", "s2-other.1", Box::new(|_| {})),
    ];
    for (case, profile, edit) in cases {
        let memory = Memory::default();
        let (membership, member, mut record) = capacity_member(&memory, profile);
        edit(&mut record);
        unavailable(membership.publish_capacity(&record).unwrap_err());
        assert_eq!(memory.raw(&membership.capacity_name(NONCE)), None, "{case}");
        assert_eq!(
            memory.raw(&membership.capacity_name(&record.nonce)),
            None,
            "{case}"
        );
        memory.set_raw(
            &membership.capacity_name(NONCE),
            &serde_json::to_vec(&record).unwrap(),
        );
        assert_eq!(
            membership.capacity(&member),
            Err(Unknown::Invalid("membership capacity record identity")),
            "{case}"
        );
    }
    let memory = Memory::default();
    let (membership, member, _) = capacity_member(&memory, "s2-fixture.1");
    memory.set_raw(&membership.capacity_name(NONCE), b"{}");
    assert_eq!(
        membership.capacity(&member),
        Err(Unknown::Invalid("membership object encoding"))
    );
}

/// Decision 41 (P2a): the write is confirmed by its readback. Other bytes
/// already under the name are 409 `writer_image_attempt_exists` and stay; a
/// refused write, an unknown one that did not land or a failed readback is
/// 503; an unknown write that landed is confirmed.
#[test]
fn a_capacity_record_is_confirmed_by_its_readback() {
    use crate::server::cloud_backup::fake::{Fault, Op};
    let memory = Memory::default();
    let (membership, _, record) = capacity_member(&memory, "s2-fixture.1");
    let name = membership.capacity_name(NONCE);
    memory.set_raw(&name, b"planted");
    let refused = membership.publish_capacity(&record).unwrap_err();
    assert!(
        refused.starts_with("writer_image_attempt_exists: "),
        "{refused}"
    );
    assert_eq!(memory.raw(&name).as_deref(), Some(&b"planted"[..]));
    for (op, fault, landed) in [
        (Op::Put, Fault::Refuse, false),
        (Op::Put, Fault::Before, false),
        (Op::Put, Fault::After, true),
        (Op::Get, Fault::Refuse, true),
    ] {
        let memory = Memory::default();
        let (membership, _, record) = capacity_member(&memory, "s2-fixture.1");
        memory.fault(op, ".capacity.json", fault, 0, 1);
        let published = membership.publish_capacity(&record);
        if (op, fault) == (Op::Put, Fault::After) {
            assert_eq!(published, Ok(()));
        } else {
            unavailable(published.unwrap_err());
        }
        assert_eq!(
            memory.raw(&membership.capacity_name(NONCE)).is_some(),
            landed,
            "{op:?} {fault:?}"
        );
    }
}
