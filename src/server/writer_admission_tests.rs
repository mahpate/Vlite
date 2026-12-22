use super::*;
use crate::server::{
    authority::{AuthorityStore, Claim, WriterProfile},
    cloud_backup::fake::{Fault, Memory, Op},
    logs,
    writer_fence::admission::{
        Budget, CutToken, SnapshotReceipt,
        tests::{attempt_identity, claim_linkage, disposable_fence, receipt},
    },
    writer_fence::{State, WriterFence},
};
use std::sync::{Arc, mpsc};

struct Fixture {
    memory: Arc<Memory>,
    store: AuthorityStore,
    claim: Claim,
    fence: WriterFence,
    cut: CutToken,
    receipt: SnapshotReceipt,
}

impl Fixture {
    fn new() -> Self {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let created = store
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (claim, _) = store.claim(&created, 1).unwrap();
        let fence = WriterFence::disposable(
            AuthorityStore::new(memory.clone(), "test/".into()),
            claim.clone(),
            attempt_identity(&claim, 9),
            claim_linkage(),
            Budget {
                commits: 10,
                bytes: 1 << 20,
            },
        )
        .unwrap();
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        fence.begin_ledger(4).unwrap();
        let cut = fence.cut_snapshot(4).unwrap();
        let receipt = receipt(&store, &claim, 4, 1);
        Self {
            memory,
            store,
            claim,
            fence,
            cut,
            receipt,
        }
    }

    fn name(&self) -> String {
        admission_name("test/", self.claim.epoch)
    }

    fn confirm(&self) {
        self.fence
            .confirm_snapshot(&self.cut, &self.receipt)
            .unwrap();
    }

    fn record(&self) -> Record {
        decode(&self.memory.raw(&self.name()).unwrap()).unwrap()
    }

    fn fail(&self) {
        self.memory
            .fault(Op::Put, &self.name(), Fault::Refuse, 0, 1);
    }
}

#[test]
fn the_admission_record_follows_the_latch_opening() {
    let memory = Arc::new(Memory::default());
    let (store, claim, fence) = disposable_fence(
        &memory,
        Budget {
            commits: 10,
            bytes: 1 << 20,
        },
        9,
    );
    fence.begin_ledger(4).unwrap();
    let cut = fence.cut_snapshot(4).unwrap();
    let receipt = receipt(&store, &claim, 4, 1);
    fence.confirm_snapshot(&cut, &receipt).unwrap();
    assert!(fence.admit_read().is_ok());
    assert!(
        memory
            .raw(&format!(
                "test/writer-attempts/v1/e-{:020}/admission.json",
                claim.epoch
            ))
            .is_some(),
        "the opened latch must publish admission evidence"
    );
}

#[test]
fn admission_record_fields_and_events_follow_the_opening() {
    let f = Fixture::new();
    let (_, _, _, since) = logs::buffer().snapshot();
    f.confirm();
    let record = f.record();
    assert_eq!(record.epoch, f.claim.epoch);
    assert_eq!(record.writer_id, f.claim.writer_id);
    assert_eq!(record.attempt_nonce, "09".repeat(16));
    assert_eq!(record.installation_id, "installation");
    assert_eq!(record.scope_id, "scope");
    assert_eq!(record.lineage, "0123456789abcdef");
    assert_eq!(record.claim_receipt_sha256, "5c".repeat(32));
    assert_eq!(
        record.opened_head,
        f.receipt.observed.record.head.clone().unwrap()
    );
    assert_eq!(
        record.opened_revision,
        f.store.read().unwrap().record.revision
    );
    assert_eq!(record.opened_etag, f.store.read().unwrap().etag);
    assert_eq!(
        record.first_head_sha256,
        cloud::sha_hex(
            &f.memory
                .raw(&first_head::first_head_name("test/", f.claim.epoch))
                .unwrap()
        )
    );
    let (entries, _, _, _) = logs::buffer().snapshot();
    let events: Vec<_> = entries
        .iter()
        .filter(|entry| {
            entry.seq > since
                && entry.fields["writer_prefix"]
                    == f.claim.writer_id.chars().take(8).collect::<String>()
        })
        .filter_map(|entry| entry.fields["event"].as_str())
        .collect();
    let at = |event| events.iter().position(|seen| *seen == event).unwrap();
    assert!(at("writer_first_head_published") < at("writer_archive_baseline_confirmed"));
    assert!(at("writer_archive_baseline_confirmed") < at("writer_admission_published"));
}

#[test]
fn no_admission_record_while_the_latch_is_closed() {
    let f = Fixture::new();
    let memory = f.memory.clone();
    f.memory.hook(Op::Get, "first-head.json", move || {
        memory.fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
    });
    assert!(f.fence.confirm_snapshot(&f.cut, &f.receipt).is_err());
    assert!(
        f.memory
            .raw(&first_head::first_head_name("test/", 1))
            .is_some()
    );
    assert!(f.memory.raw(&f.name()).is_none());
    assert!(f.fence.admit_read().is_err());

    let f = Fixture::new();
    let mut invalid = f.receipt.clone();
    invalid.database_sha256 = "f".repeat(64);
    assert!(f.fence.confirm_snapshot(&f.cut, &invalid).is_err());
    assert!(f.memory.raw(&f.name()).is_none());
}

#[test]
fn a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes() {
    let f = Fixture::new();
    f.fail();
    f.confirm();
    f.fence.admit_mutation().unwrap();
    let pending = f
        .fence
        .with_admission(|_, a| a.admission_record.pending(Instant::now(), false).unwrap())
        .unwrap();
    f.memory.fault(Op::Put, &f.name(), Fault::After, 0, 1);
    f.memory.fault(Op::Get, &f.name(), Fault::Refuse, 0, 1);
    f.confirm();
    assert_eq!(f.memory.raw(&f.name()).unwrap(), pending);
    assert_eq!(
        f.fence.with_admission(|_, a| a.admission_record.label()),
        Some("pending")
    );
    let later = receipt(&f.store, &f.claim, 4, 2);
    f.fence.confirm_snapshot(&f.cut, &later).unwrap();
    assert_eq!(f.memory.raw(&f.name()).unwrap(), pending);
    assert_eq!(
        f.fence.with_admission(|_, a| a.admission_record.label()),
        Some("published")
    );
    f.memory.remove(&f.name());
    f.confirm();
    assert!(
        f.memory.raw(&f.name()).is_none(),
        "confirmed evidence is never recreated"
    );
}

#[test]
fn a_conflicting_admission_record_is_final() {
    let f = Fixture::new();
    f.memory.set_raw(&f.name(), b"other");
    f.confirm();
    f.fence.admit_mutation().unwrap();
    f.memory.remove(&f.name());
    f.confirm();
    f.fence.retry_admission_record(Instant::now() + RETRY, true);
    assert!(f.memory.raw(&f.name()).is_none());
}

#[test]
fn a_later_baseline_opening_records_its_own_head() {
    let f = Fixture::new();
    let memory = f.memory.clone();
    f.memory.hook(Op::Get, "first-head.json", move || {
        memory.fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
    });
    assert!(f.fence.confirm_snapshot(&f.cut, &f.receipt).is_err());
    let first = f
        .memory
        .raw(&first_head::first_head_name("test/", 1))
        .unwrap();
    let later = receipt(&f.store, &f.claim, 4, 2);
    f.fence.confirm_snapshot(&f.cut, &later).unwrap();
    let record = f.record();
    assert_eq!(record.first_head_sha256, cloud::sha_hex(&first));
    assert_eq!(record.opened_head, later.observed.record.head.unwrap());
    assert_ne!(record.opened_head, f.receipt.observed.record.head.unwrap());
}

#[test]
fn the_admission_record_names_the_opening_revalidation() {
    let f = Fixture::new();
    let memory = f.memory.clone();
    f.memory.hook(Op::Get, "first-head.json", move || {
        let mut record: authority::Record =
            serde_json::from_slice(&memory.raw("test/authority.json").unwrap()).unwrap();
        record.revision = "e".repeat(32);
        memory.set_raw("test/authority.json", &serde_json::to_vec(&record).unwrap());
    });
    f.confirm();
    assert_eq!(f.record().opened_revision, "e".repeat(32));
    assert_eq!(f.record().opened_etag, f.store.read().unwrap().etag);
    assert_ne!(f.record().opened_etag, f.receipt.observed.etag);
}

#[test]
fn a_moved_head_at_the_opening_builds_no_record() {
    let f = Fixture::new();
    let memory = f.memory.clone();
    f.memory.hook(Op::Get, "first-head.json", move || {
        let mut record: authority::Record =
            serde_json::from_slice(&memory.raw("test/authority.json").unwrap()).unwrap();
        record.head.as_mut().unwrap().set_id = cloud::new_set_id(20).unwrap();
        memory.set_raw("test/authority.json", &serde_json::to_vec(&record).unwrap());
    });
    f.confirm();
    f.fence.admit_read().unwrap();
    assert!(f.memory.raw(&f.name()).is_none());
    f.fence.retry_admission_record(Instant::now() + RETRY, true);
    assert!(f.memory.raw(&f.name()).is_none());
}

#[test]
fn the_admission_record_is_written_with_the_gate_released() {
    let f = Fixture::new();
    let fence = f.fence.clone();
    f.memory.hook(Op::Put, &f.name(), move || {
        let (tx, rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            tx.send(fence.admit_read().is_ok()).unwrap();
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)), Ok(true));
        worker.join().unwrap();
    });
    f.confirm();
    assert!(f.memory.raw(&f.name()).is_some());
}

#[test]
fn a_fenced_writer_stops_retrying_its_admission_record() {
    for terminal in [State::Fenced, State::Draining, State::Stopped] {
        let f = Fixture::new();
        f.fail();
        f.confirm();
        match terminal {
            State::Fenced => {
                let observed = f.store.read().unwrap();
                f.store
                    .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
                    .unwrap();
                assert!(f.fence.verify_before_commit().is_err());
            }
            State::Draining => {
                f.fence.transition(State::Fenced).unwrap();
                f.fence.transition(State::Draining).unwrap();
            }
            State::Stopped => {
                f.fence.transition(State::Fenced).unwrap();
                f.fence.transition(State::Draining).unwrap();
                f.fence.transition(State::Stopped).unwrap();
            }
            _ => unreachable!(),
        }
        f.fence.retry_admission_record(Instant::now() + RETRY, true);
        assert!(f.memory.raw(&f.name()).is_none(), "{terminal:?}");
    }
}

#[test]
fn the_runtime_loop_retries_a_pending_admission_record() {
    let f = Fixture::new();
    f.fail();
    f.confirm();
    // The retry interval starts before publication, not when confirm returns.
    let now = f
        .fence
        .with_admission(|_, a| {
            let RecordState::Pending { last_attempt, .. } = &a.admission_record else {
                panic!("pending record");
            };
            last_attempt.expect("initial publication attempt")
        })
        .unwrap();
    f.fence.retry_admission_record(now, true);
    assert!(f.memory.raw(&f.name()).is_none());
    f.fence
        .retry_admission_record(now + RETRY - Duration::from_millis(1), true);
    assert!(f.memory.raw(&f.name()).is_none());
    f.fence.retry_admission_record(now + RETRY, true);
    assert!(f.memory.raw(&f.name()).is_some());
    let f = Fixture::new();
    f.fail();
    f.confirm();
    f.fence.with_admission(|_, a| {
        let RecordState::Pending { last_attempt, .. } = &mut a.admission_record else {
            panic!("pending record");
        };
        *last_attempt = Some(Instant::now() - RETRY);
    });
    let directory = tempfile::tempdir().unwrap();
    let runtime = Arc::new(
        crate::server::backup_policy::Runtime::open(directory.path().join("cloud-backup")).unwrap(),
    );
    let database = crate::Database::create_in_memory(1, crate::CreateOptions::default()).unwrap();
    let mut service = crate::server::Service::new(database);
    service.writer_fence = f.fence.clone();
    let ops = service.ops.clone();
    let worker_fence = f.fence.clone();
    f.memory.hook(Op::Put, &f.name(), move || {
        assert!(ops.lock_free(), "runtime retries must release the ops lock");
        worker_fence.admit_read().unwrap();
    });
    service
        .ops
        .configure_cloud(runtime, crate::server::backup_policy::Handle::new(&service));
    service
        .ops
        .configure(
            None,
            None,
            None,
            &crate::server::ops::Schedule {
                auto_interval: Some(Duration::from_secs(3600)),
                ..Default::default()
            },
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while f.memory.raw(&f.name()).is_none() {
        assert!(
            Instant::now() < deadline,
            "the ops loop never retried admission"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    service.ops.shutdown();
}

#[test]
fn a_legacy_fence_never_writes_admission_evidence() {
    let f = Fixture::new();
    let fence = WriterFence::new(
        AuthorityStore::new(f.memory.clone(), "test/".into()),
        f.claim.clone(),
    );
    fence.transition(State::Recovering).unwrap();
    fence.transition(State::Serving).unwrap();
    assert!(fence.confirm_snapshot(&f.cut, &f.receipt).is_err());
    fence.retry_admission_record(Instant::now(), false);
    assert!(f.memory.raw(&f.name()).is_none());
}

struct Verifier {
    f: Fixture,
    adapter: Adapter,
    startup: StartupBinding,
}

impl Verifier {
    fn new() -> Self {
        let f = Fixture::new();
        // The verifier binds exact receipt bytes; K1 authenticates the
        // claim's structure at the preceding first-head step.
        f.memory.set_raw(
            "test/writer-attempts/v1/e-00000000000000000001/claim.json",
            b"claim",
        );
        f.confirm();
        let claim_name = image::coordination_name("test/", 1, "claim.json");
        let first_name = first_head::first_head_name("test/", 1);
        let reference = |name: String| {
            let blob = f.memory.get(&name, MAX_BYTES).unwrap();
            ReceiptRef {
                locator: name,
                digest: cloud::sha_hex(&blob.bytes),
                revision: blob.etag,
            }
        };
        let startup = StartupBinding {
            epoch: 1,
            writer: f.claim.writer_id.clone(),
            nonce: "09".repeat(16),
            claim: reference(claim_name),
            first_head: Some(reference(first_name)),
        };
        let mut record = f.record();
        record.claim_receipt_sha256 = startup.claim.digest.clone();
        f.memory.set_raw(&f.name(), &record.encode().unwrap());
        let adapter = Adapter::new(
            cloud::Sets::new(f.memory.clone(), f.memory.clone(), true, "test/".into()),
            vec![],
            f.store.read().unwrap().record,
            0,
        );
        Self {
            f,
            adapter,
            startup,
        }
    }
}

fn category<T>(result: Result<T, PortError>, expected: &str) {
    match result {
        Err(PortError::Pending(why)) => assert_eq!(why.category, expected),
        Err(PortError::Refused(error)) if expected == "Refused" => {
            assert_eq!(error.code, "writer_fenced");
            assert_eq!(error.status, axum::http::StatusCode::CONFLICT);
        }
        _ => panic!("expected {expected}"),
    }
}

#[test]
fn admitted_returns_the_records_exact_receipt() {
    let v = Verifier::new();
    let blob = v.f.memory.get(&v.f.name(), MAX_BYTES).unwrap();
    let expected = ReceiptRef {
        locator: v.f.name(),
        digest: cloud::sha_hex(&blob.bytes),
        revision: blob.etag,
    };
    for _ in 0..2 {
        assert_eq!(v.adapter.admitted(&v.startup).ok(), Some(expected.clone()));
    }
    assert_ne!(expected.revision, v.startup.claim.revision);
}

#[test]
fn admitted_refuses_a_record_that_binds_another_startup() {
    type Change = fn(&mut Record);
    let cases: &[(&str, Change)] = &[
        ("epoch", |r| {
            r.epoch += 1;
        }),
        ("writer", |r| r.writer_id = "f".repeat(32)),
        ("nonce", |r| r.attempt_nonce = "a".repeat(32)),
        ("claim", |r| r.claim_receipt_sha256 = "e".repeat(64)),
        ("first", |r| r.first_head_sha256 = "e".repeat(64)),
        ("installation", |r| r.installation_id = "another".into()),
        ("scope", |r| r.scope_id = "another".into()),
        ("lineage", |r| r.lineage = "f".repeat(16)),
        ("head epoch", |r| r.opened_head.epoch += 1),
        ("head index", |r| {
            r.opened_head.index_sha256 = Some("d".repeat(64))
        }),
        ("head sequence", |r| r.opened_head.sequence -= 1),
    ];
    for (why, change) in cases {
        let v = Verifier::new();
        let mut record = v.f.record();
        change(&mut record);
        v.f.memory
            .set_raw(&v.f.name(), &serde_json::to_vec(&record).unwrap());
        category(v.adapter.admitted(&v.startup), "Invalid");
        assert!(v.f.memory.raw(&v.f.name()).is_some(), "{why}");
    }
}

#[test]
fn admitted_reads_a_missing_unreadable_or_malformed_record_as_pending() {
    let v = Verifier::new();
    let bytes = v.f.memory.raw(&v.f.name()).unwrap();
    v.f.memory.remove(&v.f.name());
    category(v.adapter.admitted(&v.startup), "Missing");
    v.f.memory.fault(Op::Get, &v.f.name(), Fault::Refuse, 0, 1);
    category(v.adapter.admitted(&v.startup), "Unreadable");
    for bytes in [
        b"{}".to_vec(),
        [bytes.clone(), b" ".to_vec()].concat(),
        serde_json::to_vec_pretty(&decode(&bytes).unwrap()).unwrap(),
        vec![b' '; MAX_BYTES as usize + 1],
    ] {
        v.f.memory.set_raw(&v.f.name(), &bytes);
        category(v.adapter.admitted(&v.startup), "Invalid");
    }
}

#[test]
fn admitted_rereads_the_claim_and_first_head() {
    for first in [false, true] {
        for changed_bytes in [false, true] {
            let v = Verifier::new();
            let reference = if first {
                v.startup.first_head.as_ref().unwrap()
            } else {
                &v.startup.claim
            };
            let bytes = if changed_bytes {
                b"other".to_vec()
            } else {
                v.f.memory.raw(&reference.locator).unwrap()
            };
            v.f.memory.set_raw(&reference.locator, &bytes);
            category(v.adapter.admitted(&v.startup), "Changed");
        }
        let v = Verifier::new();
        let reference = if first {
            v.startup.first_head.as_ref().unwrap()
        } else {
            &v.startup.claim
        };
        v.f.memory
            .fault(Op::Get, &reference.locator, Fault::Refuse, 0, 1);
        category(v.adapter.admitted(&v.startup), "Unreadable");
        v.f.memory.remove(&reference.locator);
        category(v.adapter.admitted(&v.startup), "Missing");
    }
}

#[test]
fn admitted_requires_the_claim_to_hold_the_authority_now() {
    let v = Verifier::new();
    v.f.memory
        .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
    category(v.adapter.admitted(&v.startup), "Unreadable");
    v.f.memory.remove("test/authority.json");
    category(v.adapter.admitted(&v.startup), "Missing");
    type Change = fn(&mut authority::Record);
    let cases: &[(&str, Change, &str)] = &[
        (
            "superseded",
            |r| {
                r.epoch += 1;
                r.head = None;
                r.phase = authority::Phase::Recovering;
            },
            "Refused",
        ),
        ("rollback", |_| {}, "Invalid"),
        ("profile", |r| r.writer_profile = None, "Invalid"),
        ("writer", |r| r.writer_id = Some("f".repeat(32)), "Invalid"),
        (
            "recovering",
            |r| {
                r.phase = authority::Phase::Recovering;
                r.head = None;
            },
            "Changed",
        ),
    ];
    for (why, change, expected) in cases {
        let mut v = Verifier::new();
        let mut record = v.f.store.read().unwrap().record;
        change(&mut record);
        if *why == "rollback" {
            v.startup.epoch += 1;
            v.startup.claim.locator = image::coordination_name("test/", 2, "claim.json");
            v.startup.first_head.as_mut().unwrap().locator =
                first_head::first_head_name("test/", 2);
        }
        v.f.memory
            .set_raw("test/authority.json", &serde_json::to_vec(&record).unwrap());
        category(v.adapter.admitted(&v.startup), expected);
    }
}

#[test]
fn admitted_needs_the_first_head_observed() {
    let mut v = Verifier::new();
    v.startup.first_head = None;
    category(v.adapter.admitted(&v.startup), "Invalid");
    let mut v = Verifier::new();
    v.startup.claim.locator = "elsewhere/claim.json".into();
    category(v.adapter.admitted(&v.startup), "Invalid");
    let mut v = Verifier::new();
    v.startup.first_head.as_mut().unwrap().locator = "elsewhere/first-head.json".into();
    category(v.adapter.admitted(&v.startup), "Invalid");
}

#[test]
fn a_published_admission_record_verifies_against_its_startup() {
    let (env, store, bytes) = enrollment::tests::fixture();
    let observed = store.read().unwrap();
    let epoch = observed.record.epoch;
    let claim_name = image::coordination_name("vlite/prod/", epoch, "claim.json");
    let claim_blob = env.meta.get(&claim_name, MAX_BYTES).unwrap();
    let claim_receipt = image::decode_claim_receipt(&claim_blob.bytes).unwrap();
    let claim = Claim {
        epoch,
        writer_id: observed.record.writer_id.clone().unwrap(),
        revision: claim_receipt.claim_revision.clone(),
    };
    let identity = AttemptIdentity {
        installation_id: observed.record.installation_id.clone(),
        scope_id: observed.record.scope_id.clone(),
        lineage: observed.record.lineage.clone(),
        target: serde_json::from_slice(&bytes).unwrap(),
        epoch,
        writer_id: claim.writer_id.clone(),
        attempt: super::super::attempt::AttemptNonce::new([0xbb; 16]),
    };
    let fence = WriterFence::disposable(
        AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
        claim,
        identity,
        ClaimLinkage {
            claim_receipt_sha256: cloud::sha_hex(&claim_blob.bytes),
            memory_binding_generation: 0,
        },
        Budget {
            commits: 10,
            bytes: 1 << 20,
        },
    )
    .unwrap();
    fence.transition(State::Recovering).unwrap();
    fence.transition(State::Serving).unwrap();
    let head = observed.record.head.as_ref().unwrap();
    fence.begin_ledger(head.sequence).unwrap();
    let cut = fence.cut_snapshot(head.sequence).unwrap();
    env.meta
        .remove(&first_head::first_head_name("vlite/prod/", epoch));
    fence
        .confirm_snapshot(
            &cut,
            &SnapshotReceipt {
                observed: observed.clone(),
                set_id: head.set_id.clone(),
                database_sha256: head.chain_sha256.clone(),
            },
        )
        .unwrap();
    let mut lifecycle = observed.record.clone();
    lifecycle.revision = claim_receipt.attempt.revision;
    let adapter = Adapter::new(env.sets.clone(), bytes, lifecycle, 0);
    let startup = StartupBinding {
        epoch,
        writer: observed.record.writer_id.unwrap(),
        nonce: claim_receipt.attempt.nonce,
        claim: ReceiptRef {
            locator: claim_name,
            digest: cloud::sha_hex(&claim_blob.bytes),
            revision: claim_blob.etag,
        },
        first_head: None,
    };
    let startup = adapter
        .observe_first_head(&startup)
        .ok()
        .expect("K1 first head");
    let actual = adapter.admitted(&startup).ok().expect("admission");
    assert_eq!(actual.locator, admission_name("vlite/prod/", epoch));
    assert_eq!(
        actual.digest,
        cloud::sha_hex(&env.meta.raw(&actual.locator).unwrap())
    );
    let current = store.read().unwrap();
    store
        .prepare_transfer(&current, epoch, &current.record.revision)
        .unwrap();
    category(adapter.admitted(&startup), "Refused");
}

#[test]
fn the_adapter_observes_matching_changed_and_superseded_first_heads() {
    let (env, store, bytes) = enrollment::tests::fixture();
    let observed = store.read().unwrap();
    let verified = enrollment::verify(
        &env.sets,
        "vlite/prod/",
        &bytes,
        enrollment::Expect::default(),
    )
    .unwrap();
    let binding = verified.binding();
    let startup = StartupBinding {
        epoch: binding.epoch,
        writer: binding.writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        claim: ReceiptRef {
            locator: binding.claim.name.clone(),
            digest: binding.claim.sha256.clone(),
            revision: binding.claim.etag.clone(),
        },
        first_head: None,
    };
    let mut lifecycle = observed.record.clone();
    lifecycle.revision = "a".repeat(32);
    let adapter = Adapter::new(env.sets.clone(), bytes, lifecycle, 0);
    let next = adapter.observe_first_head(&startup).ok().unwrap();
    assert_eq!(next.first_head.unwrap().digest, binding.first_head.sha256);
    let mut changed = startup.clone();
    changed.claim.revision = "another".into();
    category(adapter.observe_first_head(&changed), "Invalid");
    store
        .prepare_transfer(&observed, startup.epoch, &observed.record.revision)
        .unwrap();
    category(adapter.observe_first_head(&startup), "Refused");
}

#[test]
fn a_late_failure_cannot_undo_a_confirmed_record() {
    let f = Fixture::new();
    f.fail();
    f.confirm();
    let bytes = f
        .fence
        .with_admission(|_, a| a.admission_record.pending(Instant::now(), false).unwrap())
        .unwrap();
    f.fence.retry_admission_record(Instant::now(), false);
    f.fence.with_admission(|_, a| {
        assert!(!a.admission_record.settle(&bytes, Err(Unpublished::Failed)));
        assert_eq!(a.admission_record.label(), "published");
    });
}

#[test]
fn a_checkpoint_confirmation_retries_the_opening_record() {
    use crate::server::cloud_backup::archive::Checkpoint;
    use crate::server::writer_fence::admission::CheckpointReceipt;
    let f = Fixture::new();
    f.fail();
    f.confirm();
    f.fence.with_admission(|_, a| a.reserve(5, 100).unwrap());
    let cut = f
        .fence
        .cut_checkpoint(
            5,
            &crate::LogSegment {
                lineage: 1,
                header: vec![],
                base_sequence: 4,
                last_sequence: 5,
                head_sequence: 5,
                frames: vec![0; 100],
            },
        )
        .unwrap();
    let mut head = f.receipt.observed.record.head.clone().unwrap();
    head.sequence = 5;
    head.index_sha256 = Some("b".repeat(64));
    head.chain_sha256 = "f".repeat(64);
    f.store
        .advance_head(&f.claim, &f.store.read().unwrap(), head)
        .unwrap();
    f.fence
        .confirm_checkpoint(
            &cut,
            &CheckpointReceipt {
                set_id: f.receipt.set_id.clone(),
                checkpoint: Checkpoint {
                    sequence: 5,
                    base_sequence: 4,
                    segment_sha256: "d".repeat(64),
                    segment_bytes: 100,
                    bundle_sha256: "e".repeat(64),
                    bundle_bytes: 1,
                    chain_sha256: "f".repeat(64),
                    captured_unix_ms: 1,
                },
            },
        )
        .unwrap();
    assert_eq!(
        f.record().opened_head,
        f.receipt.observed.record.head.unwrap()
    );
}
