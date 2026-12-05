use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef, WriterProfile},
    cloud_backup::{
        Cond, ObjectStore, Sets,
        fake::{Fault, Memory, Op},
    },
    failover::operations::phase_two::lifecycle::suffix::qualification,
    image_quarantine::MeasurementProfile,
    reader_apply::closure::{production::Backend, production::tests::adapter_fixture},
    tenant_provisioning::{
        landed_fixture::Landed,
        trusted_invocation::{C4Refs, StorePair, TrustedInvocation},
    },
    writer_authority::image::{
        history::{Process, Provenance},
        membership::{Expected, MemberDraft},
    },
};
use serde_json::{Value, json};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const PREFIX: &str = "authority/";
const PROFILE: &str = "measured-volume";

struct World {
    lab: Landed,
    authority: Arc<Memory>,
    claimed: ClaimedInvocation,
    startup: contract::StartupBinding,
    identity: contract::SuffixIdentity,
    round: contract::VolumeRoundRef,
    readers: closure::ResolvedClosure,
    context: Context,
    head: String,
}

fn readers() -> closure::ResolvedClosure {
    let (env, verified, binding, sources, authorizer, startup) = adapter_fixture();
    let backend = Backend::verified(&env.sets, &verified, &binding)
        .unwrap()
        .with_absent(Arc::new(sources))
        .with_startup(startup)
        .with_no_readers(authorizer);
    let owner = closure::Owner {
        owner_digest: "1".repeat(64),
        fence: 1,
    };
    backend.take_over(&owner).unwrap();
    closure::begin(&backend, &backend, &env.sets, &verified, &binding, &owner)
        .unwrap()
        .finish(&backend, &backend, &env.sets, &verified)
        .unwrap()
}

impl World {
    fn new() -> Self {
        let memory = Arc::new(Memory::default());
        let authority = AuthorityStore::new(memory.clone(), PREFIX.into());
        let initial = authority
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (claim, claimed) = authority.claim(&initial, 42).unwrap();
        let base = HeadRef {
            epoch: claim.epoch,
            set_id: "20261202T000000Z-0123456789abcdef".into(),
            manifest_sha256: "a".repeat(64),
            index_sha256: None,
            sequence: 10,
            chain_sha256: "b".repeat(64),
        };
        authority
            .advance_head(&claim, &claimed, base.clone())
            .unwrap();
        let lab = Landed::over(memory.clone(), PREFIX);
        let t = authority.read().unwrap();
        let (claim, claimed) = authority.claim(&t, 43).unwrap();
        let head = HeadRef {
            epoch: claim.epoch,
            set_id: "20261203T000000Z-0123456789abcdef".into(),
            ..base.clone()
        };
        let advanced = authority
            .advance_head(&claim, &claimed, head.clone())
            .unwrap();
        let target = json!({
            "account": "target", "container": "container", "prefix": PREFIX
        });
        let attempt = image::AttemptRecord {
            installation_id: "installation".into(),
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
            target: serde_json::from_value(target.clone()).unwrap(),
            epoch: claim.epoch,
            nonce: "5a".repeat(16),
            revision: t.record.revision.clone(),
            etag: t.etag.clone(),
            base: image::BaseRef {
                set_id: base.set_id,
                epoch: base.epoch,
                sequence: base.sequence,
                manifest_sha256: base.manifest_sha256,
            },
        };
        let receipt = image::Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: attempt.clone(),
            writer_id: claim.writer_id.clone(),
            claim_epoch: claim.epoch,
            claim_revision: claim.revision.clone(),
            claimed_unix_ms: 43,
        };
        let claim_name = image::coordination_name(PREFIX, claim.epoch, image::CLAIM_FILE);
        let bytes = serde_json::to_vec(&receipt).unwrap();
        image::decode_claim_receipt(&bytes).unwrap();
        let tag = memory.put(&claim_name, &bytes, Cond::Create).unwrap();
        let claim_ref = contract::ReceiptRef {
            locator: claim_name,
            digest: cloud::sha_hex(&bytes),
            revision: tag,
        };
        let first = first_head::FirstHead {
            schema: first_head::SCHEMA.into(),
            epoch: claim.epoch,
            writer_id: claim.writer_id.clone(),
            attempt_nonce: attempt.nonce.clone(),
            claim_receipt_sha256: claim_ref.digest.clone(),
            head: head.clone(),
            head_revision: advanced.record.revision,
            head_etag: advanced.etag,
            memory_binding_generation: 0,
        };
        let head_name = first_head::first_head_name(PREFIX, claim.epoch);
        let bytes = first.encode().unwrap();
        let tag = memory.put(&head_name, &bytes, Cond::Create).unwrap();
        let startup = contract::StartupBinding {
            claim: claim_ref,
            epoch: claim.epoch,
            writer: claim.writer_id,
            nonce: attempt.nonce.clone(),
            first_head: Some(contract::ReceiptRef {
                locator: head_name,
                digest: cloud::sha_hex(&bytes),
                revision: tag,
            }),
        };
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: "installation".into(),
            scope: "scope".into(),
            lineage: "0123456789abcdef".into(),
            store_prefix: PREFIX.into(),
            measurement: Some(MeasurementProfile {
                measurement_profile_id: PROFILE.into(),
                capacity_profile_digest: "c".repeat(64),
            }),
        };
        Membership::open(memory.as_ref(), PREFIX, claim.epoch)
            .unwrap()
            .register(MemberDraft {
                nonce: attempt.nonce,
                context: context.clone(),
                volume: "volume".into(),
                provenance: Provenance {
                    process: Process::Unavailable,
                    replica: None,
                    binary_sha256: "d".repeat(64),
                },
                expected: Expected {
                    revision: attempt.revision,
                    etag: attempt.etag,
                    base: attempt.base,
                },
                registered_unix_ms: 42,
            })
            .unwrap();
        let candidate = qualification::tests::candidate();
        let mut binding = candidate["binding"].clone();
        let scope = |container: &str, prefix: &str| {
            json!({
                "resolver_id": "vlite.trusted-store/1",
                "endpoint": "https://target.example",
                "account": "target", "container": container, "prefix": prefix
            })
        };
        binding["scope"]["tenant_id"] = TENANT.into();
        binding["scope"]["authority"] = scope("container", PREFIX);
        binding["scope"]["operations"] = scope("control", "ops/");
        binding["archive"] = scope("data", PREFIX);
        let pair = |store: Arc<dyn ObjectStore>, container: &str, prefix: &str| {
            StorePair::for_test(
                store,
                serde_json::from_value(scope(container, prefix)).unwrap(),
            )
        };
        let invocation = TrustedInvocation::for_test(
            lab.operations(),
            1_700_000_000_123,
            serde_json::from_value(binding).unwrap(),
            serde_json::to_vec(&target).unwrap(),
            Sets::new(
                memory.clone(),
                Arc::new(Memory::default()),
                false,
                PREFIX.into(),
            ),
            pair(memory.clone(), "container", PREFIX),
            pair(lab.memory().clone(), "control", "ops/"),
            pair(Arc::new(Memory::default()), "data", PREFIX),
            pair(Arc::new(Memory::default()), "evidence", "c4/"),
            C4Refs::for_test(
                serde_json::from_value(candidate["c4"]["foundation"].clone()).unwrap(),
                serde_json::from_value(candidate["archive_target"].clone()).unwrap(),
            ),
        )
        .unwrap();
        let owned = lab.claim("custodian").unwrap();
        let reservation = resolve_suffix_reservation(
            transfer::journal(lab.operations()),
            lab.landed().phase_two_id(),
            match &lab.intent().payload {
                Payload::Transfer { target, .. } => target,
                _ => unreachable!(),
            },
            lab.landed().receipt(),
        )
        .unwrap();
        let identity = contract::SuffixIdentity {
            tenant: TENANT.into(),
            operation_id: owned.operation_id().into(),
            phase_two_id: lab.landed().phase_two_id().into(),
            request_digest: lab.intent().request_digest.clone(),
            target_digest: "e".repeat(64),
            authority_store_id: "https://target.example/container".into(),
            authority_prefix: PREFIX.into(),
            lifecycle_generation: owned.lifecycle_generation(),
            attempt: owned.attempt().into(),
            fence: owned.fence_generation(),
            reservation_id: reservation.reservation_id().into(),
            reservation_generation: reservation.generation(),
            transfer_receipt: owned.transfer_receipt().into(),
            context_digest: "f".repeat(64),
            measurement_profile: PROFILE.into(),
        };
        let claimed = invocation
            .claimed(
                super::super::Objects::new(lab.memory().clone(), "control/state.json"),
                lab.intent().clone(),
                transfer::landed(lab.operations(), lab.intent())
                    .unwrap()
                    .unwrap(),
                owned,
            )
            .unwrap();
        Self {
            lab,
            authority: memory,
            claimed,
            startup,
            identity,
            round: contract::VolumeRoundRef {
                volume: "volume".into(),
                round: "round-one".into(),
                roster_revision: "native-etag".into(),
                inventory_revision: "inventory".into(),
                dependencies: Vec::new(),
            },
            readers: readers(),
            context,
            head: head.set_id,
        }
    }

    fn custody(&self) -> Arc<dyn SuffixCustody> {
        // Through the claimed invocation's accessor (item 8), so these pin
        // that it hands `held_custody` the startup unchanged.
        self.claimed.suffix_custody(self.startup.clone())
    }

    fn lifecycle(&self, custody: &dyn SuffixCustody) -> Lifecycle {
        custody
            .expected_lifecycle(&self.identity, &self.round, &self.readers)
            .unwrap()
    }

    fn seal(&self) -> Seal {
        Seal {
            operation_id: self.identity.operation_id.clone(),
            lifecycle_generation: self.identity.lifecycle_generation,
            fence: self.identity.fence,
            transfer_digest: self.identity.transfer_receipt.clone(),
            successor_epoch: self.lab.landed().epoch(),
            sealed_unix_ms: 1,
        }
    }

    fn edit_slot(&self, edit: impl FnOnce(&mut Value)) {
        let name = "control/state.json";
        let mut value: Value =
            serde_json::from_slice(&self.lab.memory().raw(name).unwrap()).unwrap();
        edit(&mut value["lifecycle"][0]);
        self.lab
            .memory()
            .set_raw(name, &serde_json::to_vec(&value).unwrap());
    }
}

#[test]
fn lifecycle_uses_every_named_source_and_records_all_rounds() {
    let w = World::new();
    let custody = w.custody();
    let expected = Lifecycle {
        context: w.context.clone(),
        operation: w.identity.operation_id.clone(),
        generation: w.identity.lifecycle_generation,
        owner: w.identity.attempt.clone(),
        fence: w.identity.fence,
        reservation: w.identity.reservation_id.clone(),
        reservation_generation: w.identity.reservation_generation,
        transfer_digest: w.identity.transfer_receipt.clone(),
        successor: AttemptKey {
            context: w.context.clone(),
            epoch: w.startup.epoch,
            writer: w.startup.writer.clone(),
            nonce: Nonce::from_bytes(&[0x5a; 16]).unwrap(),
        },
        successor_head: w.head.clone(),
        reader: ReaderRequirement::NoReadersRequired(w.readers.digest().into()),
        round: w.round.round.clone(),
    };
    assert_eq!(w.lifecycle(&*custody), expected);
    RecordOwnership::check(&*custody, &expected).unwrap();
    MembershipOwnership::check(&*custody, &w.seal()).unwrap();
    let mut next = w.round.clone();
    next.round = "round-two".into();
    let second = custody
        .expected_lifecycle(&w.identity, &next, &w.readers)
        .unwrap();
    assert_eq!(second.round, "round-two");
    RecordOwnership::check(&*custody, &second).unwrap();
    RecordOwnership::check(&*custody, &expected).unwrap();
    assert!(RecordOwnership::check(&*w.custody(), &expected).is_err());
}

fn changed(value: &Value) -> Value {
    match value {
        Value::String(_) => json!("different"),
        Value::Number(_) => json!(value.as_u64().unwrap() + 1),
        _ => panic!("unexpected field: {value}"),
    }
}

#[test]
fn every_identity_ownership_mismatch_refuses_without_recording() {
    let w = World::new();
    let valid = w.lifecycle(&*w.custody());
    for field in [
        "operation_id",
        "lifecycle_generation",
        "attempt",
        "fence",
        "transfer_receipt",
        "reservation_id",
        "reservation_generation",
        "measurement_profile",
    ] {
        let custody = w.custody();
        let mut identity = serde_json::to_value(&w.identity).unwrap();
        identity[field] = changed(&identity[field]);
        let identity = serde_json::from_value(identity).unwrap();
        assert!(
            custody
                .expected_lifecycle(&identity, &w.round, &w.readers)
                .is_err(),
            "{field}"
        );
        assert!(
            RecordOwnership::check(&*custody, &valid).is_err(),
            "{field}"
        );
    }
}

#[test]
fn every_observed_startup_field_must_equal_live_receipts() {
    let w = World::new();
    for path in [
        vec!["claim", "locator"],
        vec!["claim", "digest"],
        vec!["claim", "revision"],
        vec!["epoch"],
        vec!["writer"],
        vec!["nonce"],
        vec!["first_head", "locator"],
        vec!["first_head", "digest"],
        vec!["first_head", "revision"],
    ] {
        let mut startup = serde_json::to_value(&w.startup).unwrap();
        let mut field = &mut startup;
        for component in &path {
            field = &mut field[*component];
        }
        *field = changed(field);
        let custody = held_custody(&w.claimed, serde_json::from_value(startup).unwrap());
        assert!(
            custody
                .expected_lifecycle(&w.identity, &w.round, &w.readers)
                .is_err(),
            "{path:?}"
        );
    }
    let mut startup = w.startup.clone();
    startup.first_head = None;
    assert!(
        held_custody(&w.claimed, startup)
            .expected_lifecycle(&w.identity, &w.round, &w.readers)
            .is_err()
    );
}

fn leaves(value: &Value, path: Vec<String>, out: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                let mut next = path.clone();
                next.push(name.clone());
                leaves(value, next, out);
            }
        }
        Value::Array(values) => {
            for (i, value) in values.iter().enumerate() {
                let mut next = path.clone();
                next.push(i.to_string());
                leaves(value, next, out);
            }
        }
        _ => out.push(path),
    }
}

#[test]
fn unreturned_lifecycle_and_every_changed_leaf_are_refused() {
    let w = World::new();
    let custody = w.custody();
    let lifecycle = w.lifecycle(&*custody);
    let value = serde_json::to_value(&lifecycle).unwrap();
    let mut paths = Vec::new();
    leaves(&value, Vec::new(), &mut paths);
    for path in paths {
        let mut edited = value.clone();
        let mut leaf = &mut edited;
        for component in &path {
            leaf = if leaf.is_array() {
                &mut leaf[component.parse::<usize>().unwrap()]
            } else {
                &mut leaf[component]
            };
        }
        *leaf = changed(leaf);
        let other: Lifecycle = serde_json::from_value(edited).unwrap();
        assert!(
            RecordOwnership::check(&*custody, &other).is_err(),
            "{path:?}"
        );
    }
    assert!(RecordOwnership::check(&*w.custody(), &lifecycle).is_err());
}

#[test]
fn seal_checks_exactly_its_five_ownership_fields_not_timestamp() {
    let w = World::new();
    let custody = w.custody();
    let seal = w.seal();
    MembershipOwnership::check(&*custody, &seal).unwrap();
    for field in [
        "operation_id",
        "lifecycle_generation",
        "fence",
        "transfer_digest",
        "successor_epoch",
    ] {
        let mut value = serde_json::to_value(&seal).unwrap();
        value[field] = changed(&value[field]);
        assert!(
            MembershipOwnership::check(&*custody, &serde_json::from_value(value).unwrap()).is_err(),
            "{field}"
        );
    }
    let mut timestamp = seal.clone();
    timestamp.sealed_unix_ms = u64::MAX;
    MembershipOwnership::check(&*custody, &timestamp).unwrap();
    let mut predecessor = seal;
    predecessor.successor_epoch -= 1;
    assert!(MembershipOwnership::check(&*custody, &predecessor).is_err());
}

fn assert_lost(w: &World, custody: &dyn SuffixCustody, lifecycle: &Lifecycle) {
    assert!(RecordOwnership::check(custody, lifecycle).is_err());
    assert!(MembershipOwnership::check(custody, &w.seal()).is_err());
    assert!(
        custody
            .expected_lifecycle(&w.identity, &w.round, &w.readers)
            .is_err()
    );
}

#[test]
fn slot_release_rereservation_generation_kind_digest_and_cancellation_revoke_custody() {
    for change in 0..6 {
        let w = World::new();
        let custody = w.custody();
        let lifecycle = w.lifecycle(&*custody);
        w.edit_slot(|entry| match change {
            0 => {
                entry["slot"] = json!({
                    "state": "released",
                    "operation_id": w.identity.operation_id,
                    "terminal_digest": "0".repeat(64)
                })
            }
            1 => entry["slot"]["operation_id"] = "0".repeat(32).into(),
            2 => entry["slot"]["request_digest"] = "0".repeat(64).into(),
            3 => entry["slot"]["kind"] = "retire".into(),
            4 => entry["generation"] = json!(w.identity.lifecycle_generation + 1),
            5 => entry["slot"]["cancellation_requested"] = true.into(),
            _ => unreachable!(),
        });
        w.lab.objects().read().unwrap();
        assert_lost(&w, &*custody, &lifecycle);
    }
}

#[test]
fn higher_fence_revokes_both_ownership_traits() {
    let w = World::new();
    let custody = w.custody();
    let lifecycle = w.lifecycle(&*custody);
    let predecessor = w
        .lab
        .operations()
        .suffix_predecessor(&w.identity.operation_id)
        .unwrap();
    let newer = w
        .lab
        .operations()
        .claim_staged_suffix(
            w.lab.objects(),
            w.lab.intent(),
            "new-custodian",
            predecessor.fence() + 1,
            w.lab.landed(),
            &predecessor,
        )
        .unwrap();
    assert!(newer.fence_generation() > w.identity.fence);
    assert_lost(&w, &*custody, &lifecycle);
}

#[test]
fn missing_retained_reservation_revokes_both_ownership_traits() {
    let w = World::new();
    let custody = w.custody();
    let lifecycle = w.lifecycle(&*custody);
    w.lab.memory().remove(&w.identity.reservation_id);
    assert_lost(&w, &*custody, &lifecycle);
}

#[test]
fn newer_reservation_generation_revokes_both_ownership_traits() {
    let w = World::new();
    let custody = w.custody();
    let lifecycle = w.lifecycle(&*custody);
    let reservation = &w.identity.reservation_id;
    let (parent, _) = reservation.rsplit_once('/').unwrap();
    w.lab.memory().set_raw(
        &format!(
            "{parent}/{:020}.json",
            w.identity.reservation_generation + 1
        ),
        b"{}",
    );
    assert_lost(&w, &*custody, &lifecycle);
}

#[test]
fn authority_receipts_are_read_again_on_each_expected_lifecycle() {
    for claim in [true, false] {
        let w = World::new();
        let custody = w.custody();
        let prior = w.lifecycle(&*custody);
        let name = if claim {
            &w.startup.claim.locator
        } else {
            &w.startup.first_head.as_ref().unwrap().locator
        };
        let bytes = w.authority.raw(name).unwrap();
        w.authority.set_raw(name, &bytes);
        assert!(
            custody
                .expected_lifecycle(&w.identity, &w.round, &w.readers)
                .is_err()
        );
        RecordOwnership::check(&*custody, &prior).unwrap();
    }
}

#[test]
fn both_reader_requirements_keep_the_exact_closure_digest() {
    let digest = "d".repeat(64);
    assert_eq!(
        reader_requirement(&ClosureKind::Handoff, &digest),
        ReaderRequirement::Handoff(digest.clone())
    );
    let absent = readers();
    assert_eq!(
        reader_requirement(absent.kind(), absent.digest()),
        ReaderRequirement::NoReadersRequired(absent.digest().into())
    );
}

#[test]
fn custody_retains_shared_invocation_after_caller_drops_it() {
    let w = World::new();
    let custody = w.custody();
    let lifecycle = w.lifecycle(&*custody);
    let seal = w.seal();
    drop(w);
    RecordOwnership::check(&*custody, &lifecycle).unwrap();
    MembershipOwnership::check(&*custody, &seal).unwrap();
}

#[test]
fn store_faults_on_every_live_read_never_authorize() {
    for op in [Op::Get, Op::List] {
        for check in 0..3 {
            let mut failed_reads = 0;
            for skip in 0..32 {
                let w = World::new();
                let custody = w.custody();
                let lifecycle = w.lifecycle(&*custody);
                w.lab.memory().fault(op, "", Fault::Before, skip, 1);
                let result = match check {
                    0 => RecordOwnership::check(&*custody, &lifecycle),
                    1 => MembershipOwnership::check(&*custody, &w.seal()),
                    _ => custody
                        .expected_lifecycle(&w.identity, &w.round, &w.readers)
                        .map(|_| ()),
                };
                if result.is_ok() {
                    break;
                }
                failed_reads += 1;
            }
            assert!(
                (if op == Op::Get { 5..32 } else { 1..32 }).contains(&failed_reads),
                "{op:?} check={check}: {failed_reads} live reads"
            );
        }
    }
    let mut failed_reads = 0;
    for skip in 0..32 {
        let w = World::new();
        let custody = w.custody();
        w.authority.fault(Op::Get, "", Fault::Before, skip, 1);
        if custody
            .expected_lifecycle(&w.identity, &w.round, &w.readers)
            .is_ok()
        {
            break;
        }
        failed_reads += 1;
    }
    assert!(
        (4..32).contains(&failed_reads),
        "{failed_reads} authority reads"
    );
}

/// DD-009 E7 item 9 phase 2: the K+V pair through lane I's custody (KV-G1).
#[path = "suffix_custody_kv_tests.rs"]
mod kv_custody;
