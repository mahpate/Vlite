//! Resource fencing and explicit missing-producer Pending evidence.

use super::super::records::{ObjectRecordStore, RecordOwnership};
use super::*;
use crate::server::cloud_backup::{
    Blob, Cond, ObjectStore, StoreError,
    fake::{Memory, Op},
};

struct CurrentOwner;

impl RecordOwnership for CurrentOwner {
    fn check(&self, _: &Lifecycle) -> Evidence<()> {
        Ok(())
    }
}

impl SuffixCustody for CurrentOwner {
    fn expected_lifecycle(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Evidence<Lifecycle> {
        Err(Unknown::Missing("test does not construct a closure"))
    }
}

struct LiveCustody {
    expected: Lifecycle,
    held: std::sync::atomic::AtomicBool,
}

impl RecordOwnership for LiveCustody {
    fn check(&self, lifecycle: &Lifecycle) -> Evidence<()> {
        if self.held.load(std::sync::atomic::Ordering::SeqCst) && *lifecycle == self.expected {
            Ok(())
        } else {
            Err(Unknown::Changed)
        }
    }
}

impl SuffixCustody for LiveCustody {
    fn expected_lifecycle(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Evidence<Lifecycle> {
        self.check(&self.expected)?;
        Ok(self.expected.clone())
    }
}

fn classification() -> Classification {
    let (lifecycle, fake) = super::super::tests::fixture();
    match super::super::tests::run(&lifecycle, &fake).completion {
        Completion::Complete(receipt) => receipt.record().classification.clone(),
        other => panic!("{other:?}"),
    }
}

fn sealed_roster(volumes: &[&str]) -> SealedRoster {
    use crate::server::writer_authority::image::{
        BaseRef,
        history::Process,
        membership::{Expected, MEMBER_SCHEMA, Member, Seal},
    };
    let mut context = classification().lifecycle.context;
    context.measurement = Some(MeasurementProfile {
        measurement_profile_id: "measurement-v1".into(),
        capacity_profile_digest: "7".repeat(64),
    });
    SealedRoster {
        epoch: 1,
        seal: Seal {
            operation_id: "retiring-operation".into(),
            lifecycle_generation: 3,
            fence: 5,
            transfer_digest: "8".repeat(64),
            successor_epoch: 2,
            sealed_unix_ms: 123,
        },
        revision: "\"native-etag-not-an-ordinal\"".into(),
        inventory: "9".repeat(64),
        members: volumes
            .iter()
            .enumerate()
            .map(|(index, volume)| {
                let nonce = format!("{:032x}", index + 1);
                Member {
                    schema: MEMBER_SCHEMA.into(),
                    seq: index as u64 + 1,
                    prior: (index > 0).then(|| "a".repeat(64)),
                    epoch: 1,
                    operation_id: format!("start-{nonce}"),
                    child: format!("a-{nonce}"),
                    nonce,
                    context: context.clone(),
                    volume: (*volume).into(),
                    replica: Some("replica".into()),
                    process: Process::Linux {
                        pid: 12,
                        start_ticks: 34,
                        boot_id: "boot".into(),
                    },
                    binary_sha256: "b".repeat(64),
                    expected: Expected {
                        revision: "c".repeat(32),
                        etag: "authority-etag".into(),
                        base: BaseRef {
                            set_id: "base".into(),
                            manifest_sha256: "d".repeat(64),
                            epoch: 0,
                            sequence: 0,
                        },
                    },
                    registered_unix_ms: 100,
                }
            })
            .collect(),
    }
}

#[test]
fn sealed_membership_maps_every_volume_and_only_linked_members() {
    for volumes in [vec!["one"], vec!["one", "two", "one", "three"]] {
        let sealed = sealed_roster(&volumes);
        let rounds = mapped_rounds(&sealed).unwrap();
        let mut expected = volumes.clone();
        expected.sort_unstable();
        expected.dedup();
        let mut actual: Vec<_> = rounds.iter().map(|r| r.volume.as_str()).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected);
        for round in rounds {
            assert_eq!(round.roster_revision, sealed.revision);
            assert_eq!(round.inventory_revision, sealed.inventory);
        }
        let context = &sealed.members[0].context;
        let roster = mapped_roster(&sealed, context).unwrap();
        assert!(roster.sealed && roster.complete);
        assert_eq!(roster.operation, sealed.seal.operation_id);
        assert_eq!(roster.revision, sealed.members.len() as u64);
        assert_eq!(roster.registered.len(), sealed.members.len());
        for (registered, member) in roster.registered.iter().zip(&sealed.members) {
            assert_eq!(registered.operation, member.operation_id);
            assert_eq!(registered.key.root.private_volume, member.volume);
            assert_eq!(registered.key.root.generated_child, member.child);
        }
        assert!(roster.observations.is_empty());
        assert_eq!(
            inventory::validate(&roster, context, &sealed.seal.operation_id),
            Err(Unknown::Missing("exact root observation"))
        );
    }
}

#[test]
fn sealed_projection_duplicates_are_refused_by_s6() {
    let mut sealed = sealed_roster(&["one", "two"]);
    sealed.members[1].nonce = sealed.members[0].nonce.clone();
    let context = &sealed.members[0].context;
    let mut roster = mapped_roster(&sealed, context).unwrap();
    // Supply observations so validation reaches the duplicate, not the
    // intentionally missing observation of the first inaccessible member.
    roster.observations = roster
        .registered
        .iter()
        .map(|r| RootObservation {
            root: r.key.root.clone(),
            provenance: Provenance::ExactPrivateChild,
            allocated_bytes: Ok(0),
        })
        .collect();
    assert_eq!(
        inventory::validate(&roster, context, &sealed.seal.operation_id),
        Err(Unknown::Invalid("registered provisional identity"))
    );
}

#[test]
fn seal_ownership_checks_every_fact_and_live_custody_each_time() {
    let lifecycle = classification().lifecycle;
    let custody = LiveCustody {
        expected: lifecycle.clone(),
        held: true.into(),
    };
    let seal = Seal {
        operation_id: lifecycle.operation.clone(),
        lifecycle_generation: lifecycle.generation,
        fence: lifecycle.fence,
        transfer_digest: lifecycle.transfer_digest.clone(),
        successor_epoch: lifecycle.successor.epoch,
        sealed_unix_ms: 123,
    };
    let ownership = SealOwnership {
        custody: &custody,
        lifecycle: &lifecycle,
        seal: seal.clone(),
    };
    assert_eq!(ownership.check(&seal), Ok(()));
    for field in [
        "operation_id",
        "lifecycle_generation",
        "fence",
        "transfer_digest",
        "successor_epoch",
        "sealed_unix_ms",
    ] {
        let mut changed = serde_json::to_value(&seal).unwrap();
        changed[field] = if changed[field].is_number() {
            (changed[field].as_u64().unwrap() + 1).into()
        } else {
            "changed".into()
        };
        assert_eq!(
            ownership.check(&serde_json::from_value(changed).unwrap()),
            Err(Unknown::Changed),
            "{field}"
        );
    }
    custody
        .held
        .store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(ownership.check(&seal), Err(Unknown::Changed));
}

#[test]
fn committed_projection_cannot_use_unfenced_read_back() {
    let (lifecycle, fake) = super::super::tests::fixture();
    let receipt = match super::super::tests::run(&lifecycle, &fake).completion {
        Completion::Complete(receipt) => receipt,
        other => panic!("{other:?}"),
    };
    let record = &receipt.record().classification;
    let memory = Memory::default();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&lifecycle).unwrap();
    store.append(record, receipt.record().digest).unwrap();
    assert!(matches!(
        committed(&receipt, &store, &lifecycle, &Boundary(record.clone())),
        VolumeOutcome::Committed(_)
    ));
    let mut next = lifecycle.clone();
    next.fence += 1;
    next.owner = "new-owner".into();
    store.take_over(&next).unwrap();
    assert!(
        store.read_back(receipt.record().digest).is_ok(),
        "retained history is still readable"
    );
    assert!(
        matches!(committed(&receipt, &store, &lifecycle, &Boundary(record.clone())),
        VolumeOutcome::Pending(reasons) if reasons.iter().any(|r| r.category == "Changed"))
    );
}

#[test]
fn inaccessible_member_pending_names_nonce_volume_and_producer() {
    let sealed = sealed_roster(&["lost-volume", "other-volume"]);
    assert!(matches!(inaccessible_members(&sealed, "lost-volume"),
        VolumeOutcome::Pending(reasons) if reasons.len() == 1
            && reasons[0].category == "Missing"
            && reasons[0].subject.contains(&sealed.members[0].nonce)
            && reasons[0].subject.contains("lost-volume")
            && reasons[0].subject.contains("producer 4")
            && reasons[0].subject.contains("exact root observation")));
}

#[test]
fn membership_scaffold_is_producer_named_pending_with_no_store_effects() {
    struct Source(std::sync::Arc<Memory>, u64);
    impl MembershipSource for Source {
        fn membership(&self) -> Evidence<Membership<'_>> {
            Membership::open(self.0.as_ref(), "authority/", self.1)
                .map_err(|_| Unknown::Invalid("test membership"))
        }
    }
    let memory = std::sync::Arc::new(Memory::default());
    let lifecycle = classification().lifecycle;
    let custody = std::sync::Arc::new(LiveCustody {
        expected: lifecycle.clone(),
        held: true.into(),
    });
    let membership =
        Membership::open(memory.as_ref(), "authority/", lifecycle.successor.epoch - 1).unwrap();
    let mut identity = identity();
    identity.operation_id.clone_from(&lifecycle.operation);
    identity.lifecycle_generation = lifecycle.generation;
    identity.fence = lifecycle.fence;
    identity.reservation_id.clone_from(&lifecycle.reservation);
    identity.reservation_generation = lifecycle.reservation_generation;
    identity
        .transfer_receipt
        .clone_from(&lifecycle.transfer_digest);
    let adapter = ClassificationAdapter::new(
        std::sync::Arc::new(Source(memory.clone(), lifecycle.successor.epoch - 1)),
        custody,
        lifecycle.clone(),
        123,
    );
    assert!(matches!(adapter.rounds(&identity),
        Err(PortError::Pending(reason)) if reason.category == "Missing"
            && reason.subject.contains("producer 1")
            && reason.subject.contains("membership unwired")));
    assert!(matches!(
        RoundSources::new(&membership, &lifecycle.context).roster(),
        Err(Unknown::Missing(_))
    ));
    assert!(memory.names().is_empty());
}

#[test]
fn custody_loss_after_payload_prevents_the_next_effect() {
    let memory = Memory::default();
    let record = classification();
    let custody = std::sync::Arc::new(LiveCustody {
        expected: record.lifecycle.clone(),
        held: true.into(),
    });
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        custody.as_ref(),
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    let lost = custody.clone();
    memory.hook(Op::Put, "/payloads/", move || {
        lost.held.store(false, std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(
        store.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    assert!(!memory.names().iter().any(|name| name.contains("/commits/")));
}

#[test]
fn acting_append_requires_resource_fence_installation() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    assert_eq!(
        store.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    assert!(memory.names().is_empty());
}

#[test]
fn equal_fence_from_another_owner_cannot_take_over() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    let mut other = record.lifecycle.clone();
    other.owner = "other-owner".into();
    assert_eq!(store.take_over(&other), Err(Unknown::Changed));
    store.append(&record, digest(&record)).unwrap();
}

#[test]
fn exact_readback_rejects_takeover_during_boundary_read() {
    struct TakeoverBoundary<'a> {
        store: &'a ObjectRecordStore<'a, Memory, CurrentOwner>,
        record: Classification,
    }
    impl AuthorityView for TakeoverBoundary<'_> {
        fn authority(&self) -> Evidence<Authority> {
            let mut next = self.record.lifecycle.clone();
            next.fence += 1;
            next.owner = "takeover-during-read".into();
            self.store.take_over(&next)?;
            Ok(self.record.authority.clone())
        }
        fn dependencies(&self) -> Evidence<Dependencies> {
            Ok(self.record.dependencies.clone())
        }
    }
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    store.append(&record, digest(&record)).unwrap();
    assert_eq!(
        store.read_exact(
            digest(&record),
            &record.lifecycle,
            &record.dependencies,
            &TakeoverBoundary {
                store: &store,
                record: record.clone()
            },
        ),
        Err(Unknown::Changed)
    );
}

#[test]
fn installed_owner_must_not_regress_behind_newest_commit() {
    let memory = Memory::default();
    let mut record = classification();
    record.lifecycle.fence = 5;
    let legacy = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    legacy.append(&record, digest(&record)).unwrap();
    let head_name = memory
        .names()
        .into_iter()
        .find(|n| n.ends_with("/head"))
        .unwrap();
    let original = memory.raw(&head_name).unwrap();
    let fenced = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    let mut older = record.lifecycle.clone();
    older.fence = 3;
    assert_eq!(fenced.take_over(&older), Err(Unknown::Changed));
    assert_eq!(
        memory.raw(&head_name).unwrap(),
        original,
        "a refused takeover must not wedge the durable head"
    );

    let mut head: serde_json::Value = serde_json::from_slice(&original).unwrap();
    head["owner"] = serde_json::json!({
        "operation": older.operation, "generation": older.generation,
        "owner": older.owner, "fence": older.fence,
        "reservation": older.reservation, "reservation_generation": older.reservation_generation,
    });
    memory.set_raw(&head_name, &serde_json::to_vec(&head).unwrap());
    assert_eq!(fenced.read_back(digest(&record)), Err(Unknown::Changed));
}

#[test]
fn malformed_head_owner_fields_fail_closed() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    let name = memory
        .names()
        .into_iter()
        .find(|n| n.ends_with("/head"))
        .unwrap();
    let original: serde_json::Value = serde_json::from_slice(&memory.raw(&name).unwrap()).unwrap();
    for field in [
        "operation",
        "generation",
        "owner",
        "fence",
        "reservation",
        "reservation_generation",
    ] {
        let mut malformed = original.clone();
        malformed["owner"][field] = if malformed["owner"][field].is_number() {
            0.into()
        } else {
            "".into()
        };
        memory.set_raw(&name, &serde_json::to_vec(&malformed).unwrap());
        assert_eq!(
            store.read_back(digest(&record)),
            Err(Unknown::Persistence),
            "{field}"
        );
        assert_eq!(
            store.take_over(&record.lifecycle),
            Err(Unknown::Persistence),
            "{field}"
        );
    }
}

#[test]
fn takeover_retires_old_owner_at_store_request_not_callback() {
    let memory = std::sync::Arc::new(Memory::default());
    let old = classification();
    let store = ObjectRecordStore::fenced(
        memory.as_ref(),
        "authority/",
        old.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&old.lifecycle).unwrap();
    let mut successor = old.lifecycle.clone();
    successor.owner = "successor-owner".into();
    successor.fence += 1;
    let backend = memory.clone();
    memory.hook(Op::Put, "/head", move || {
        let takeover = ObjectRecordStore::fenced(
            backend.as_ref(),
            "authority/",
            successor.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        takeover.take_over(&successor).unwrap();
    });
    assert_eq!(store.append(&old, digest(&old)), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
    assert!(
        memory
            .names()
            .iter()
            .any(|name| name.contains("/payloads/"))
    );
}

fn identity() -> contract::SuffixIdentity {
    contract::SuffixIdentity {
        tenant: "0".repeat(32),
        operation_id: "1".repeat(32),
        phase_two_id: "2".repeat(64),
        request_digest: "3".repeat(64),
        target_digest: "4".repeat(64),
        authority_store_id: "store".into(),
        authority_prefix: "authority/".into(),
        lifecycle_generation: 1,
        attempt: "attempt".into(),
        fence: 1,
        reservation_id: "reservation".into(),
        reservation_generation: 1,
        transfer_receipt: "5".repeat(64),
        context_digest: "6".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

#[test]
fn missing_fleet_membership_is_pending_not_an_empty_roster() {
    assert!(matches!(
        ClassificationAdapter::unwired().rounds(&identity()),
        Err(PortError::Pending(reason))
            if reason.category == "Missing"
                && reason.subject.contains("producer 1")
    ));
    let sources = RoundSources::unwired();
    assert!(matches!(sources.roster(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.authority(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.dependencies(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.protections(), Err(Unknown::Missing(_))));
}

#[test]
fn all_unknown_categories_remain_distinct_pending_reasons() {
    for (unknown, expected) in [
        (Unknown::Missing("member"), "Missing"),
        (Unknown::Unreadable("member"), "Unreadable"),
        (Unknown::Invalid("member"), "Invalid"),
        (Unknown::Changed, "Changed"),
        (Unknown::Persistence, "Persistence"),
        (Unknown::Capacity, "Capacity"),
    ] {
        let reason = pending(unknown, "retained-volume/round");
        assert_eq!(reason.category, expected);
        assert!(reason.subject.starts_with("retained-volume/round: "));
    }
}

struct Boundary(Classification);

impl AuthorityView for Boundary {
    fn authority(&self) -> Evidence<Authority> {
        Ok(self.0.authority.clone())
    }
    fn dependencies(&self) -> Evidence<Dependencies> {
        Ok(self.0.dependencies.clone())
    }
}

#[test]
fn exact_readback_requires_index_full_lifecycle_and_current_boundary() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    store.append(&record, digest(&record)).unwrap();
    let exact = || {
        store.read_exact(
            digest(&record),
            &record.lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        )
    };
    assert_eq!(exact().unwrap().classification, record);
    for field in [
        "operation",
        "generation",
        "owner",
        "fence",
        "reservation",
        "reservation_generation",
        "transfer_digest",
        "successor_head",
        "round",
    ] {
        let mut lifecycle = serde_json::to_value(&record.lifecycle).unwrap();
        if lifecycle[field].is_number() {
            lifecycle[field] = (lifecycle[field].as_u64().unwrap() + 1).into();
        } else {
            lifecycle[field] = "changed".into();
        }
        let lifecycle: Lifecycle = serde_json::from_value(lifecycle).unwrap();
        assert_eq!(
            store.read_exact(
                digest(&record),
                &lifecycle,
                &record.dependencies,
                &Boundary(record.clone()),
            ),
            Err(Unknown::Changed),
            "{field}"
        );
    }
    for field in [
        "authority_etag",
        "roster_revision",
        "pin_revision",
        "upload_revision",
        "process_revision",
        "lifecycle_revision",
        "capacity_revision",
        "operation_digest",
        "inventory_digest",
        "evidence_digest",
    ] {
        let mut changed = record.clone();
        let mut dependencies = serde_json::to_value(&record.dependencies).unwrap();
        if dependencies[field].is_number() {
            dependencies[field] = (dependencies[field].as_u64().unwrap() + 1).into();
        } else {
            dependencies[field] = "changed".into();
        }
        changed.dependencies = serde_json::from_value(dependencies).unwrap();
        assert_eq!(
            store.read_exact(
                digest(&record),
                &record.lifecycle,
                &record.dependencies,
                &Boundary(changed),
            ),
            Err(Unknown::Changed),
            "{field}"
        );
    }
    let mut lifecycle = record.lifecycle.clone();
    lifecycle.reader = ReaderRequirement::NoReadersRequired("changed-k3".into());
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    lifecycle = record.lifecycle.clone();
    lifecycle.successor.nonce = Nonce::from_bytes(&[99; 16]).unwrap();
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    lifecycle = record.lifecycle.clone();
    lifecycle.context.lineage = "other-lineage".into();
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    let head = memory
        .names()
        .into_iter()
        .find(|n| n.ends_with("/head"))
        .unwrap();
    memory.remove(&head);
    assert_eq!(exact(), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&record)), Err(Unknown::Persistence));
}

#[test]
fn legacy_bytes_and_no_resume_history_survive_fenced_takeover() {
    let memory = Memory::default();
    let record = classification();
    let legacy = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    legacy.append(&record, digest(&record)).unwrap();
    let original: Vec<_> = memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect();
    let head = original
        .iter()
        .find(|(name, _)| name.ends_with("/head"))
        .unwrap();
    let head_json: serde_json::Value = serde_json::from_slice(&head.1).unwrap();
    assert_eq!(head_json.as_object().unwrap().len(), 1);
    assert_eq!(serde_json::to_vec(&head_json).unwrap(), head.1);
    let fenced = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    assert_eq!(
        fenced.read_back(digest(&record)).unwrap().classification,
        record
    );
    assert_eq!(
        fenced.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    fenced.take_over(&record.lifecycle).unwrap();
    assert_ne!(memory.raw(&head.0).unwrap(), head.1);
    for (name, bytes) in original.iter().filter(|(name, _)| !name.ends_with("/head")) {
        assert_eq!(memory.raw(name).as_ref(), Some(bytes));
    }
    let key = record.items[0].key.as_ref().unwrap();
    assert!(
        fenced
            .no_resume(&ProvisionalKey {
                context: key.context.clone(),
                epoch: key.epoch,
                nonce: key.nonce.clone(),
                root: record.items[0].root.clone(),
            })
            .unwrap()
    );
    assert_eq!(
        fenced.read_back(digest(&record)).unwrap().classification,
        record
    );
}

#[test]
fn takeover_lost_response_settlement_and_stale_reinstallation() {
    use crate::server::cloud_backup::fake::Fault;
    for fault in [Fault::Before, Fault::After] {
        let memory = Memory::default();
        let record = classification();
        let store = ObjectRecordStore::fenced(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        memory.fault(Op::Put, "/head", fault, 0, 1);
        let result = store.take_over(&record.lifecycle);
        if fault == Fault::After {
            assert_eq!(result, Ok(()));
        } else {
            assert!(result.is_err());
            assert_eq!(
                store.append(&record, digest(&record)),
                Err(Unknown::Changed)
            );
        }

        store.take_over(&record.lifecycle).unwrap();
        store.append(&record, digest(&record)).unwrap();
        let mut next = record.lifecycle.clone();
        next.fence += 1;
        next.owner = "next-owner".into();
        store.take_over(&next).unwrap();
        assert_eq!(store.take_over(&record.lifecycle), Err(Unknown::Changed));
        assert_eq!(
            store.append(&record, digest(&record)),
            Err(Unknown::Changed)
        );
        assert_eq!(
            store.read_exact(
                digest(&record),
                &record.lifecycle,
                &record.dependencies,
                &Boundary(record.clone()),
            ),
            Err(Unknown::Changed)
        );
    }
}

type RequestHook = Box<dyn FnOnce() + Send>;

struct RequestPause {
    inner: std::sync::Arc<dyn ObjectStore>,
    before_head: std::sync::Mutex<Option<RequestHook>>,
}

impl ObjectStore for RequestPause {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.inner.get(name, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        let hook = if name.ends_with("/head") {
            self.before_head.lock().unwrap().take()
        } else {
            None
        };
        if let Some(hook) = hook {
            hook();
        }
        self.inner.put(name, bytes, cond)
    }

    fn download(&self, _: &str, _: &mut dyn std::io::Write, _: u64) -> Result<u64, StoreError> {
        panic!("classification cannot download")
    }

    fn put_file(&self, _: &str, _: &std::path::Path, _: Cond<'_>) -> Result<String, StoreError> {
        panic!("classification cannot upload files")
    }

    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("classification cannot delete")
    }

    fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
        panic!("classification cannot infer membership from a listing")
    }
}

#[test]
#[ignore = "needs loopback VLITE_AZURITE_BLOB_ENDPOINT; provisions its own disposable container"]
fn azurite_old_owner_append_rejected_at_actual_store_request() {
    use crate::server::cloud_backup::{AuthMode, Target, azure};
    use base64::Engine as _;

    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap();
    let url = reqwest::Url::parse(&endpoint).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"), "emulator only");
    let mut container = DisposableContainer {
        endpoint: endpoint.trim_end_matches('/').into(),
        name: format!(
            "packet-v-{}",
            crate::server::cloud_backup::random_hex().unwrap()
        ),
        created: false,
    };
    assert_eq!(
        container.request(reqwest::Method::PUT).unwrap(),
        reqwest::StatusCode::CREATED
    );
    container.created = true;
    let target = Target {
        account: "devstoreaccount1".into(),
        container: container.name.clone(),
        coordination_container: None,
        prefix: format!(
            "packet-v-{}/",
            crate::server::cloud_backup::random_hex().unwrap()
        ),
        endpoint: Some(endpoint),
        auth: AuthMode::EmulatorSharedKey,
        client_id: None,
    };
    // Azurite's published development key, not a production credential.
    let key = base64::engine::general_purpose::STANDARD.decode(
                "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
            ).unwrap();
    let sets = azure::connect(&target, Some(key)).unwrap();
    let (inner, prefix) = sets.coordination();
    let backend = std::sync::Arc::new(RequestPause {
        inner,
        before_head: std::sync::Mutex::new(None),
    });
    let old = classification();
    let store = ObjectRecordStore::fenced(
        backend.as_ref(),
        &prefix,
        old.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&old.lifecycle).unwrap();
    let mut next = old.clone();
    next.lifecycle.owner = "new-owner".into();
    next.lifecycle.fence += 1;
    let takeover_lifecycle = next.lifecycle.clone();
    let takeover_backend = backend.clone();
    let takeover_prefix = prefix.clone();
    *backend.before_head.lock().unwrap() = Some(Box::new(move || {
        let takeover = ObjectRecordStore::fenced(
            takeover_backend.as_ref(),
            &takeover_prefix,
            takeover_lifecycle.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        // This runs after A's final ownership check and before its real
        // conditional HTTP request; B installs and reads back before A resumes.
        takeover.take_over(&takeover_lifecycle).unwrap();
    }));
    assert_eq!(store.append(&old, digest(&old)), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
    store.append(&next, digest(&next)).unwrap();
    assert_eq!(
        store
            .read_exact(
                digest(&next),
                &next.lifecycle,
                &next.dependencies,
                &Boundary(next.clone()),
            )
            .unwrap()
            .classification,
        next
    );
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
    assert_eq!(
        container.request(reqwest::Method::DELETE).unwrap(),
        reqwest::StatusCode::ACCEPTED
    );
    container.created = false;
}

struct DisposableContainer {
    endpoint: String,
    name: String,
    created: bool,
}

impl DisposableContainer {
    fn request(&self, method: reqwest::Method) -> Result<reqwest::StatusCode, reqwest::Error> {
        use base64::Engine as _;
        let date = emulator_http_date();
        let version = "2021-08-06";
        let canonical = format!(
            "{method}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{version}\n/devstoreaccount1/devstoreaccount1/{}\nrestype:container",
            self.name,
        );
        // Azurite's published development key, never a production credential.
        let key = base64::engine::general_purpose::STANDARD.decode(
            "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
        ).unwrap();
        let signature = base64::engine::general_purpose::STANDARD.encode(
            ring::hmac::sign(
                &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key),
                canonical.as_bytes(),
            )
            .as_ref(),
        );
        Ok(reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(10))
            .build()?
            .request(
                method,
                format!("{}/{}?restype=container", self.endpoint, self.name),
            )
            .header("x-ms-date", date)
            .header("x-ms-version", version)
            .header(
                "Authorization",
                format!("SharedKey devstoreaccount1:{signature}"),
            )
            .send()?
            .status())
    }
}

impl Drop for DisposableContainer {
    fn drop(&mut self) {
        if self.created {
            match self.request(reqwest::Method::DELETE) {
                Ok(reqwest::StatusCode::ACCEPTED | reqwest::StatusCode::NOT_FOUND) => {}
                result => eprintln!("packet V disposable container cleanup failed: {result:?}"),
            }
        }
    }
}

fn emulator_http_date() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let days_of_week = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let time = seconds % 86_400;
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        days_of_week[(days % 7) as usize],
        months[(month - 1) as usize],
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}
