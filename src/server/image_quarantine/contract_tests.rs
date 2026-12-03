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
        "dece3a950ac16aba93b1e6d01731ba3d7a8c69dd804f67b788e5fa16fe0135fa"
    );
}

/// Slice E ruling D7: an attempt's item evidence encoding is versioned by
/// its context's measurement, `attempt-v3` unmeasured and `attempt-v4`
/// measured (as a registered attempt's, `golden_v2_all_attempt_shapes_replay`).
/// Both carry the exact native observed revision.
#[test]
fn golden_v3_and_v4_item_evidence() {
    let (_, mut fake) = fixture();
    let mut attempt = roster(&mut fake).attempts[0].clone();
    let mut digests = Vec::new();
    for measurement in [
        None,
        Some(MeasurementProfile {
            measurement_profile_id: "test-only-measurement".into(),
            capacity_profile_digest: "test-only-capacity-digest".into(),
        }),
    ] {
        attempt.key.context.measurement = measurement;
        let item = classify(&attempt, None, None, None, Ok(OwnerWitness::Closed));
        digests.push(records::hex(&item.evidence_digest));
    }
    assert_eq!(
        digests,
        [
            "90a7758e51bb8d9ba6901d9867d98ccbc828300593f0db54fd8f5df57c3597a7",
            "19f891e3fce48db8fd3cf43a25a51c8b8b23016f3f6783c0266768d165f5ec21"
        ]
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
        observed_revision: super::tests::REVISION.into(),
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

/// Slice E ruling D7: a registered restore binding, prepared or claimed,
/// carries the authority's exact native revision; one that is not 32
/// lowercase hex is refused like an unset one.
#[test]
fn a_registered_restore_binding_carries_the_exact_native_revision() {
    let claimed = |restore| AttemptEvidence::Claimed {
        restore,
        writer: "writer-2".into(),
    };
    let shapes: [fn(RestoreBinding) -> AttemptEvidence; 2] = [AttemptEvidence::Prepared, claimed];
    for shape in shapes {
        let (lifecycle, mut fake) = amended();
        roster(&mut fake).registered[0].evidence = shape(restore());
        assert_eq!(
            validate(roster(&mut fake), &lifecycle.context, "operation"),
            Ok(())
        );
        for malformed in super::tests::MALFORMED_REVISIONS {
            let mut binding = restore();
            binding.observed_revision = malformed.into();
            roster(&mut fake).registered[0].evidence = shape(binding);
            assert_eq!(
                validate(roster(&mut fake), &lifecycle.context, "operation"),
                Err(Unknown::Invalid("registered restore binding")),
                "{malformed:?}"
            );
        }
    }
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
            "a55c40666d2c31b44117f5de37e6239c3fe43631a52a99abecb317e723e3c681",
            Some("d9d72ed0500a4eb58caeaca2c52c0b1db1ec79930e48cb81d313be2f900ad776"),
        ),
        (
            "00d8982ce37aa16f55d946dd8dfb9e075a64ca4536aa0c30ef3b670d7b7bd7cf",
            Some("f6b67d2f9be7c641dac5842a7bc1936b58c157a57c4724218327fd2fc2b769f6"),
        ),
        (
            "e70045409b4737acfdb6b5bd8caa9c58245048ad68fc92620fa1e736d892235f",
            None,
        ),
        (
            "26b9f13164238cf50cfb11a0123dac2721eecacfcbfc8a1ff24fa4e31f6ec624",
            Some("550d58598ebdb17d2bac08adc05fa24beccadc306a9ad5077013c84c8316b064"),
        ),
        (
            "7d3af2da3ba2d9560342c4d1ac9071f30265891f5d8fd8795c1f8bfe4609d2c1",
            Some("fdc47b6536e2e3d75662f448fcdfd5944864bfd5ce999cab0610112d5da7e1cf"),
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
        "17fa8116f6b9314489eb901961149b3694c00bf47a949fae2d71c07391ca4afd"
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
