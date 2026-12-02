use super::records::{ObjectRecordStore, RecordOwnership};
use super::tests::{fixture, roster, run};
use super::*;

fn classification() -> Classification {
    let (lifecycle, fake) = fixture();
    match run(&lifecycle, &fake).completion {
        Completion::Complete(receipt) => receipt.record().classification.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn golden_v1() {
    let record = classification();
    assert_eq!(
        records::hex(&digest(&record)),
        "a7e5041dccad3d36daf25a20d603340b58cb8f31c8e92ad189f7118a49d9758b"
    );
}

use crate::server::cloud_backup::{Blob, Cond, ObjectStore, StoreError};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Default)]
struct Memory {
    objects: Mutex<BTreeMap<String, (Vec<u8>, u64)>>,
    fault: Mutex<u8>,
}

impl ObjectStore for Memory {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        let objects = self.objects.lock().unwrap();
        let (bytes, revision) = objects.get(name).ok_or(StoreError::NotFound)?;
        if bytes.len() as u64 > max {
            return Err(StoreError::TooLarge);
        }
        Ok(Blob {
            bytes: bytes.clone(),
            etag: revision.to_string(),
        })
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        let mut objects = self.objects.lock().unwrap();
        let fault = if name.ends_with("/head") {
            std::mem::take(&mut *self.fault.lock().unwrap())
        } else {
            0
        };
        if fault == 2 {
            return Err(StoreError::Unknown("unapplied".into()));
        }
        if fault == 3 {
            return Err(StoreError::Conflict);
        }
        let revision = objects.get(name).map_or(0, |(_, revision)| *revision);
        match cond {
            Cond::Create if revision != 0 => return Err(StoreError::Conflict),
            Cond::Match(etag) if revision.to_string() != etag => return Err(StoreError::Conflict),
            _ => {}
        }
        objects.insert(name.into(), (bytes.to_vec(), revision + 1));
        if fault == 1 {
            return Err(StoreError::Unknown("applied".into()));
        }
        Ok((revision + 1).to_string())
    }
    fn download(&self, _: &str, _: &mut dyn std::io::Write, _: u64) -> Result<u64, StoreError> {
        panic!("no download")
    }
    fn put_file(&self, _: &str, _: &std::path::Path, _: Cond<'_>) -> Result<String, StoreError> {
        panic!("no files")
    }
    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("no delete capability")
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect())
    }
}

struct Owner(Cell<bool>);
impl RecordOwnership for Owner {
    fn check(&self, _: &Lifecycle) -> Evidence<()> {
        if self.0.get() {
            Ok(())
        } else {
            Err(Unknown::Changed)
        }
    }
}

#[test]
fn durable_append_restart_and_lost_ack() {
    for fault in 0..4 {
        let memory = Memory::default();
        let owner = Owner(Cell::new(true));
        let record = classification();
        let hash = digest(&record);
        let backend = ObjectRecordStore::new(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &owner,
        )
        .unwrap();
        *memory.fault.lock().unwrap() = fault;
        let result = backend.append(&record, hash);
        let restarted = ObjectRecordStore::new(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &owner,
        )
        .unwrap();
        if fault < 2 {
            assert_eq!(result, Ok(()), "fault {fault}");
            let replay = restarted.read_back(hash).unwrap();
            assert_eq!(replay.revision, 1);
            assert_eq!(replay.digest, hash);
            assert_eq!(replay.classification, record);
        } else {
            assert!(result.is_err());
            assert_eq!(restarted.read_back(hash), Err(Unknown::Persistence));
        }
    }
}

#[test]
fn stale_owner_wrong_digest_and_size_refused() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(false));
    let mut record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    assert_eq!(
        backend.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    assert!(memory.objects.lock().unwrap().is_empty());
    owner.0.set(true);
    assert_eq!(backend.append(&record, [0; 32]), Err(Unknown::Persistence));
    record.lifecycle.round = "x".repeat(1_048_576);
    assert_eq!(
        backend.append(&record, digest(&record)),
        Err(Unknown::Persistence)
    );
}

#[test]
fn ledger_membership_and_missing_or_corrupt_content() {
    for corruption in 0..5 {
        let memory = Memory::default();
        let owner = Owner(Cell::new(true));
        let record = classification();
        let hash = digest(&record);
        let backend = ObjectRecordStore::new(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &owner,
        )
        .unwrap();
        backend.append(&record, hash).unwrap();
        {
            let mut objects = memory.objects.lock().unwrap();
            let name = objects
                .keys()
                .find(|k| match corruption {
                    0 => k.ends_with("/head"),
                    1 | 2 => k.contains("/payloads/"),
                    _ => k.contains("/commits/"),
                })
                .unwrap()
                .clone();
            if corruption == 0 || corruption == 1 {
                objects.remove(&name);
            } else if corruption == 2 {
                objects.get_mut(&name).unwrap().0 = b"wrong content at same digest".to_vec();
            } else {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&objects[&name].0).unwrap();
                if corruption == 3 {
                    value["generation"] = 0.into();
                } else {
                    value["prior_commit"] = serde_json::json!([9; 32].to_vec());
                }
                objects.get_mut(&name).unwrap().0 = serde_json::to_vec(&value).unwrap();
            }
        }
        assert_eq!(
            backend.read_back(hash),
            Err(Unknown::Persistence),
            "corruption {corruption}"
        );
    }
}

#[test]
fn append_history_is_monotonic_and_binds_fence_round() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let mut record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    let original = digest(&record);
    backend.append(&record, original).unwrap();
    record.lifecycle.round = "round-2".into();
    assert_ne!(original, digest(&record));
    let mut fenced = record.clone();
    fenced.lifecycle.fence += 1;
    assert_ne!(digest(&record), digest(&fenced));
    backend.append(&record, digest(&record)).unwrap();
    assert_eq!(backend.read_back(digest(&record)).unwrap().revision, 2);
    assert_eq!(backend.read_back(original).unwrap().revision, 1);
    record.items[0].disposition = Disposition::Live;
    assert!(backend.append(&record, digest(&record)).is_err());
}

fn amended() -> (Lifecycle, super::tests::Fake) {
    let (mut lifecycle, mut fake) = fixture();
    let measurement = Some(MeasurementProfile {
        measurement_profile_id: "test-only-measurement".into(),
        capacity_profile_digest: "test-only-capacity-digest".into(),
    });
    lifecycle.context.measurement = measurement.clone();
    lifecycle.successor.context = lifecycle.context.clone();
    let authority = fake.authority.as_mut().unwrap();
    authority.context = lifecycle.context.clone();
    authority.attempt = lifecycle.successor.clone();
    fake.sample.as_mut().unwrap().measurement = measurement;
    let r = roster(&mut fake);
    r.schema = 2;
    let old = r.attempts.remove(0);
    r.registered.push(RegisteredAttempt {
        schema: 2,
        key: ProvisionalKey {
            context: lifecycle.context.clone(),
            epoch: old.key.epoch,
            nonce: old.key.nonce,
            root: old.root,
        },
        operation: old.operation,
        intent_digest: old.intent_digest,
        evidence: AttemptEvidence::ClaimNotStarted {
            settled_no_work: Ok("settled-no-work".into()),
        },
        stage: Stage::Disposed,
        no_resume: true,
        effects_settled: Ok(true),
        set_ids: old.set_ids,
        objects_digest: old.objects_digest,
        tombstone_revision: old.tombstone_revision,
        late_upload: false,
    });
    (lifecycle, fake)
}

fn restore() -> RestoreBinding {
    RestoreBinding {
        observed_revision: 1,
        observed_etag: "base-etag".into(),
        base_set: "base".into(),
        base_digest: "base-digest".into(),
        base_epoch: 3,
        base_sequence: 4,
        receipt_digest: "receipt".into(),
    }
}

#[test]
fn truthful_early_failure_and_intent_only_evidence() {
    for failed in [false, true] {
        let (lifecycle, mut fake) = amended();
        if failed {
            roster(&mut fake).registered[0].evidence = AttemptEvidence::PreparationFailed {
                settled_no_work: Ok("failed-restore-settled".into()),
            };
        }
        let result = run(&lifecycle, &fake);
        assert!(
            matches!(result.completion, Completion::Complete(_)),
            "{result:?}"
        );
        assert!(result.items[0].key.is_none(), "must not invent a writer");
        assert!(result.items[0].provisional.is_some());
        assert_eq!(result.items[0].disposition, Disposition::Quarantined);
        roster(&mut fake).registered[0].evidence = if failed {
            AttemptEvidence::PreparationFailed {
                settled_no_work: Err(Unknown::Missing("settlement")),
            }
        } else {
            AttemptEvidence::ClaimNotStarted {
                settled_no_work: Ok(String::new()),
            }
        };
        assert!(matches!(
            run(&lifecycle, &fake).completion,
            Completion::PendingClassification(_)
        ));
    }
}

#[test]
fn amended_claim_states_never_invent_confirmed_writer() {
    for evidence in [
        AttemptEvidence::ClaimOutcomeUnknown,
        AttemptEvidence::Prepared(restore()),
        AttemptEvidence::Claimed {
            restore: restore(),
            writer: "writer-2".into(),
        },
    ] {
        let (lifecycle, mut fake) = amended();
        let a = &mut roster(&mut fake).registered[0];
        a.key.epoch = lifecycle.successor.epoch;
        a.key.nonce = lifecycle.successor.nonce.clone();
        a.evidence = evidence.clone();
        a.no_resume = false;
        fake.owner = Ok(OwnerWitness::Active);
        let result = run(&lifecycle, &fake);
        if matches!(evidence, AttemptEvidence::Claimed { .. }) {
            assert_eq!(result.items[0].disposition, Disposition::Live);
            assert!(
                matches!(result.completion, Completion::Complete(_)),
                "{result:?}"
            );
        } else {
            assert_ne!(result.items[0].disposition, Disposition::Live);
            assert!(matches!(
                result.completion,
                Completion::PendingClassification(_)
            ));
        }
    }
}

#[test]
fn exact_installation_lineage_and_measurement_binding() {
    let (lifecycle, mut fake) = amended();
    let mut recreated = lifecycle.context.clone();
    recreated.lineage = "new-tenant-lineage".into();
    assert_ne!(recreated, lifecycle.context);
    assert_eq!(recreated.incarnation, "installation");
    for failure in 0..4 {
        let (lifecycle, mut fake) = amended();
        match failure {
            0 => fake.authority.as_mut().unwrap().context.incarnation = "installation ".into(),
            1 => roster(&mut fake).registered[0].key.context = recreated.clone(),
            2 => {
                fake.sample
                    .as_mut()
                    .unwrap()
                    .measurement
                    .as_mut()
                    .unwrap()
                    .measurement_profile_id = "other".into()
            }
            _ => {
                fake.sample
                    .as_mut()
                    .unwrap()
                    .measurement
                    .as_mut()
                    .unwrap()
                    .capacity_profile_digest = "other".into()
            }
        }
        assert!(matches!(
            run(&lifecycle, &fake).completion,
            Completion::PendingClassification(_)
        ));
    }
    roster(&mut fake).registered[0].evidence = AttemptEvidence::PreparationFailed {
        settled_no_work: Ok("settled".into()),
    };
    assert!(matches!(
        run(&lifecycle, &fake).completion,
        Completion::Complete(_)
    ));
}

#[test]
fn zero_revision_is_not_a_receipt() {
    let (lifecycle, mut fake) = fixture();
    fake.zero_revision = true;
    assert!(matches!(
        run(&lifecycle, &fake).completion,
        Completion::PendingClassification(_)
    ));
}

#[test]
fn golden_v2_all_attempt_shapes_replay() {
    let mut goldens = Vec::new();
    for evidence in [
        AttemptEvidence::PreparationFailed {
            settled_no_work: Ok("settled".into()),
        },
        AttemptEvidence::ClaimNotStarted {
            settled_no_work: Ok("settled".into()),
        },
        AttemptEvidence::ClaimOutcomeUnknown,
        AttemptEvidence::Prepared(restore()),
        AttemptEvidence::Claimed {
            restore: restore(),
            writer: "retired-writer".into(),
        },
    ] {
        let (lifecycle, mut fake) = amended();
        roster(&mut fake).registered[0].evidence = evidence;
        let result = run(&lifecycle, &fake);
        let item_digest = records::hex(&result.items[0].evidence_digest);
        let record_digest = match result.completion {
            Completion::Complete(receipt) => {
                let record = &receipt.record().classification;
                let memory = Memory::default();
                let owner = Owner(Cell::new(true));
                let backend = ObjectRecordStore::new(
                    &memory,
                    "authority/",
                    lifecycle.context.clone(),
                    &owner,
                )
                .unwrap();
                backend.append(record, digest(record)).unwrap();
                assert_eq!(
                    backend.read_back(digest(record)).unwrap().classification,
                    *record
                );
                Some(records::hex(&digest(record)))
            }
            Completion::PendingClassification(_) => None,
        };
        goldens.push((item_digest, record_digest));
    }
    let expected = [
        (
            "17c3dba3459185e2ed67e4a3f83d26868dd1fddf2cc4bae231c8cb7cc9cc7607",
            Some("894dc4a6d6b471b3fb6ca0a3be209f8edd44357be08555fa2262e9f5ea4a61c2"),
        ),
        (
            "d1f95dffe22ebdeae9b6528fffa9a0cec1dce424118a3b9746de6a558a00bd5b",
            Some("8da3cd0cfe1d5a9ea09e554e27262fee63ddcbd113fded80943e01eb48d6f5f5"),
        ),
        (
            "06576392f81b9014f4c6eab18700df23de85fd29d45ff0ffe9b3789e7f224fb1",
            None,
        ),
        (
            "0bf5bc10f46df5de005fdf44d41f4d4c533966b9b4307cbd8ffdd90bed3780b1",
            Some("08fb5438a92890cb76c71b1e81949fe9e985b29db18cad3170b17801b0881b37"),
        ),
        (
            "034592df22cc1396de914620e2e1fefcadc7571512fc7eabb4a0f8eb57ef5cee",
            Some("1c1199c8f54d6fbbe53f96384b874636c0ec2f54d91114b08030fb3a1dab7fa0"),
        ),
    ]
    .into_iter()
    .map(|(item, record)| (item.to_owned(), record.map(str::to_owned)))
    .collect::<Vec<_>>();
    assert_eq!(goldens, expected);
}

#[test]
fn golden_v2_and_json_restart_replay() {
    let (lifecycle, fake) = amended();
    let record = match run(&lifecycle, &fake).completion {
        Completion::Complete(r) => r.record().classification.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(record.schema, 2);
    let bytes = serde_json::to_vec(&record).unwrap();
    let replay: Classification = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record, replay);
    assert_eq!(
        records::hex(&digest(&record)),
        "bce44374f0f135e5d77b44da6ce5e0aaa1bd27a27061323bddb78431c308b9f9"
    );
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let backend =
        ObjectRecordStore::new(&memory, "authority/", lifecycle.context.clone(), &owner).unwrap();
    backend.append(&record, digest(&record)).unwrap();
    assert_eq!(
        backend.read_back(digest(&replay)).unwrap().classification,
        record
    );
}

#[test]
fn existing_payload_must_match_exact_content() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    *memory.fault.lock().unwrap() = 2;
    assert!(backend.append(&record, digest(&record)).is_err());
    {
        let mut objects = memory.objects.lock().unwrap();
        let name = objects
            .keys()
            .find(|k| k.contains("/payloads/"))
            .unwrap()
            .clone();
        objects.get_mut(&name).unwrap().0 = b"wrong bytes occupying the addressed object".to_vec();
    }
    assert_eq!(
        backend.append(&record, digest(&record)),
        Err(Unknown::Persistence)
    );
}
#[test]
fn corrupt_prior_and_omitted_no_resume_history_are_not_forgotten() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let mut record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    let first = digest(&record);
    backend.append(&record, first).unwrap();
    let key = record.items[0].key.clone().unwrap();
    let provisional = ProvisionalKey {
        context: key.context,
        epoch: key.epoch,
        nonce: key.nonce,
        root: record.items[0].root.clone(),
    };
    record.items.clear();
    record.lifecycle.round = "round-2".into();
    let second = digest(&record);
    backend.append(&record, second).unwrap();
    assert_eq!(backend.no_resume(&provisional), Ok(true));
    {
        let mut objects = memory.objects.lock().unwrap();
        let prior = objects
            .iter()
            .find(|(k, (v, _))| {
                k.contains("/commits/")
                    && serde_json::from_slice::<serde_json::Value>(v).unwrap()["generation"] == 1
            })
            .unwrap()
            .0
            .clone();
        objects.remove(&prior);
    }
    assert_eq!(backend.read_back(second), Err(Unknown::Persistence));
    assert_eq!(backend.no_resume(&provisional), Err(Unknown::Persistence));
}

#[test]
fn capacity_reservation_binds_measurement_before_allocation() {
    let (lifecycle, mut fake) = amended();
    fake.sample
        .as_mut()
        .unwrap()
        .measurement
        .as_mut()
        .unwrap()
        .capacity_profile_digest = "stale".into();
    assert_eq!(
        reserve(
            &fake,
            &lifecycle.context,
            "volume",
            Peak {
                additional_bytes: 0,
                inodes: 0
            }
        ),
        Err(Unknown::Capacity)
    );
}

#[test]
fn unresolved_claim_never_becomes_live() {
    let (lifecycle, mut fake) = fixture();
    let attempt = &mut roster(&mut fake).attempts[0];
    attempt.key = lifecycle.successor.clone();
    attempt.prepared.as_mut().unwrap().key = attempt.key.clone();
    attempt.no_resume = false;
    attempt.claim = Claim::Pending;
    fake.owner = Ok(OwnerWitness::Active);
    let assessment = run(&lifecycle, &fake);
    assert_ne!(assessment.items[0].disposition, Disposition::Live);
}

#[test]
fn match_append_faults_and_stale_owner_before_commit() {
    for fault in 0..4 {
        let memory = Memory::default();
        let owner = Owner(Cell::new(true));
        let mut record = classification();
        let backend = ObjectRecordStore::new(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &owner,
        )
        .unwrap();
        let first = digest(&record);
        backend.append(&record, first).unwrap();
        record.lifecycle.round = "round-2".into();
        *memory.fault.lock().unwrap() = fault;
        let appended = backend.append(&record, digest(&record));
        if fault < 2 {
            assert_eq!(appended, Ok(()));
            assert_eq!(backend.read_back(digest(&record)).unwrap().revision, 2);
        } else {
            assert!(appended.is_err());
            assert_eq!(
                backend.read_back(digest(&record)),
                Err(Unknown::Persistence)
            );
        }
        assert_eq!(backend.read_back(first).unwrap().revision, 1);
    }
    struct Superseded(Cell<u32>);
    impl RecordOwnership for Superseded {
        fn check(&self, _: &Lifecycle) -> Evidence<()> {
            let reads = self.0.get();
            self.0.set(reads + 1);
            if reads == 0 {
                Ok(())
            } else {
                Err(Unknown::Changed)
            }
        }
    }
    let memory = Memory::default();
    let owner = Superseded(Cell::new(0));
    let record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    assert_eq!(
        backend.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    assert!(
        memory
            .objects
            .lock()
            .unwrap()
            .keys()
            .any(|k| k.contains("/payloads/"))
    );
    assert_eq!(
        backend.read_back(digest(&record)),
        Err(Unknown::Persistence)
    );
}

#[test]
fn amended_roster_requires_measurement_even_without_registered_attempts() {
    let (lifecycle, mut fake) = fixture();
    roster(&mut fake).schema = 2;
    assert!(validate(roster(&mut fake), &lifecycle.context, &lifecycle.operation).is_err());
}

#[test]
fn unsupported_descriptor_with_missing_chunk_never_resolves() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    backend.append(&record, digest(&record)).unwrap();
    {
        let mut objects = memory.objects.lock().unwrap();
        let missing_chunk = [8u8; 32];
        let descriptor = serde_json::to_vec(&serde_json::json!({
            "encoding": 2, "chunks": [{"payload_digest": missing_chunk}]
        }))
        .unwrap();
        let payload_digest: [u8; 32] = Sha256::digest(&descriptor).into();
        let mut commit: serde_json::Value = serde_json::from_slice(
            &objects
                .iter()
                .find(|(k, _)| k.contains("/commits/"))
                .unwrap()
                .1
                .0,
        )
        .unwrap();
        commit["payload_digest"] = serde_json::to_value(payload_digest).unwrap();
        let commit = serde_json::to_vec(&commit).unwrap();
        let commit_digest: [u8; 32] = Sha256::digest(&commit).into();
        objects.insert(
            format!(
                "authority/image-quarantine/v1/payloads/{}",
                records::hex(&payload_digest)
            ),
            (descriptor, 1),
        );
        objects.insert(
            format!(
                "authority/image-quarantine/v1/commits/{}",
                records::hex(&commit_digest)
            ),
            (commit, 1),
        );
        let head = objects
            .keys()
            .find(|k| k.ends_with("/head"))
            .unwrap()
            .clone();
        objects.get_mut(&head).unwrap().0 =
            serde_json::to_vec(&serde_json::json!({"commit": commit_digest})).unwrap();
    }
    assert_eq!(
        backend.read_back(digest(&record)),
        Err(Unknown::Persistence)
    );
}

#[test]
fn recreated_tenant_cannot_resolve_prior_lineage() {
    let memory = Memory::default();
    let owner = Owner(Cell::new(true));
    let record = classification();
    let backend = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &owner,
    )
    .unwrap();
    backend.append(&record, digest(&record)).unwrap();
    let mut recreated = record.lifecycle.context.clone();
    recreated.lineage = "recreated-tenant".into();
    let backend = ObjectRecordStore::new(&memory, "authority/", recreated, &owner).unwrap();
    assert_eq!(
        backend.read_back(digest(&record)),
        Err(Unknown::Persistence)
    );
}
