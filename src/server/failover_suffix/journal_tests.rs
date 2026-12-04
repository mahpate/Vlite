use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef, WriterProfile},
    cloud_backup::fake::{Fault, Memory, Op},
    credentials, tenants,
};
use serde_json::{Value, json};
use std::sync::{
    Arc, Barrier,
    atomic::{AtomicUsize, Ordering},
};

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const CONTROL: &str = "control/state.json";
const PREFIX: &str = "ops";
const NOW: u64 = 1_700_000_000_000;

/// A reference no log holds, for closes refused before their tail is read
/// (cancelled, fenced, already closed or with an action unsettled).
fn never_sealed() -> contract::EventRef {
    contract::EventRef {
        sequence: 1,
        parent: None,
        digest: "0".repeat(64),
    }
}

struct Lab {
    memory: Arc<Memory>,
    operations: Operations,
    objects: Objects,
    intent: Intent,
    landed: TransferLanded,
}

impl Lab {
    fn new() -> Self {
        Self::build("transfer", false)
    }

    fn build(key: &str, headless: bool) -> Self {
        let memory = Arc::new(Memory::default());
        let deployments = Deployments::new(memory.clone(), CONTROL, PREFIX);
        let objects = Objects::new(memory.clone(), CONTROL);
        let operations = Operations::new(memory.clone(), PREFIX);
        let (credentials, _) = credentials::tests::issued(&[], 0x77);
        objects
            .create(
                Snapshot::import(&credentials, Some(&tenants::Store::for_test(Vec::new())))
                    .unwrap(),
                NOW,
            )
            .unwrap();
        let target_store = Arc::new(Memory::default());
        let authority = AuthorityStore::new(target_store.clone(), "authority/".into());
        let created = authority
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (claim, claimed) = authority.claim(&created, 42).unwrap();
        if !headless {
            authority
                .advance_head(
                    &claim,
                    &claimed,
                    HeadRef {
                        epoch: 1,
                        set_id: "20261118T000000Z-0123456789abcdef".into(),
                        manifest_sha256: "c".repeat(64),
                        index_sha256: Some("d".repeat(64)),
                        sequence: 10,
                        chain_sha256: "e".repeat(64),
                    },
                )
                .unwrap();
        }
        let authority = transfer::Authority::new(
            target_store,
            "authority/",
            "https://target.example/container",
        );
        let report = transfer::report(&objects, &authority, TENANT).unwrap();
        let mut target = report["target"].clone();
        target["target_id"] = "dedicated".into();
        target["app_resource_id"] =
            "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer"
                .into();
        target["environment_resource_id"] =
            "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env"
                .into();
        target["route_receipt_digest"] = "a".repeat(64).into();
        let payload = Payload::Transfer {
            tenant_id: TENANT.into(),
            target: serde_json::from_value(target).unwrap(),
            acknowledgement: TransferAcknowledgement {
                report_id: report["report"]["report_id"].as_str().unwrap().into(),
                expected_epoch: DecimalU64::from(report["report"]["epoch"].as_u64().unwrap()),
                expected_revision: report["report"]["revision"].as_str().unwrap().into(),
            },
        };
        let ops = &operations;
        let intent = ops.accept("admin", key, &payload, &[], NOW).unwrap().intent;
        let Payload::Transfer { target, .. } = &intent.payload else {
            unreachable!()
        };
        let marked = transfer::check(&authority, TENANT, target).unwrap();
        transfer::reserve(ops, &objects, &intent, &marked, NOW).unwrap();
        transfer::bind(ops, &objects, &authority, &intent).unwrap();
        let transferred =
            transfer::work(deployments.slots(), ops, &authority, &intent, "prefix").unwrap();
        transfer::record(ops, &intent, &transferred).unwrap();
        let landed = transfer::landed(ops, &intent).unwrap().unwrap();
        Self {
            memory,
            operations,
            objects,
            intent,
            landed,
        }
    }

    fn ops(&self) -> &Operations {
        &self.operations
    }
    fn predecessor(&self) -> SuffixPredecessor {
        self.ops()
            .suffix_predecessor(&self.intent.operation_id)
            .unwrap()
    }
    fn claim(
        &self,
        attempt: &str,
        predecessor: &SuffixPredecessor,
    ) -> Result<SuffixOwned, ApiError> {
        self.ops().claim_suffix(
            &self.objects,
            &self.intent,
            attempt,
            &self.landed,
            predecessor,
        )
    }
    /// The staged claim of `attempt` at `fence` (item 8).
    fn staged(
        &self,
        attempt: &str,
        fence: u64,
        predecessor: &SuffixPredecessor,
    ) -> Result<SuffixOwned, ApiError> {
        self.ops().claim_staged_suffix(
            &self.objects,
            &self.intent,
            attempt,
            fence,
            &self.landed,
            predecessor,
        )
    }
    fn raw(&self) -> Vec<u8> {
        self.memory
            .raw(&self.ops().name(&self.intent.operation_id, "journal.json"))
            .unwrap()
    }
    fn edit_journal(&self, edit: impl FnOnce(&mut Value)) {
        let mut value: Value = serde_json::from_slice(&self.raw()).unwrap();
        edit(&mut value);
        self.memory.set_raw(
            &self.ops().name(&self.intent.operation_id, "journal.json"),
            &serde_json::to_vec(&value).unwrap(),
        );
    }
    fn identity(&self, owned: &SuffixOwned) -> contract::SuffixIdentity {
        let Payload::Transfer { target, .. } = &self.intent.payload else {
            unreachable!()
        };
        contract::SuffixIdentity {
            tenant: TENANT.into(),
            operation_id: self.intent.operation_id.clone(),
            phase_two_id: self.landed.phase_two_id().into(),
            request_digest: self.intent.request_digest.clone(),
            target_digest: sha256_hex(&serde_json::to_vec(target).unwrap()),
            authority_store_id: target.authority_store_id.clone(),
            authority_prefix: target.authority_prefix.clone(),
            lifecycle_generation: owned.lifecycle_generation(),
            attempt: owned.attempt().into(),
            fence: owned.fence.epoch,
            reservation_id: self.landed.phase_two_id().into(),
            reservation_generation: 1,
            transfer_receipt: owned.transfer_receipt().into(),
            context_digest: "d".repeat(64),
            measurement_profile: "measurement-v1".into(),
        }
    }
    fn receipt(&self) -> contract::ReceiptRef {
        contract::ReceiptRef {
            locator: "retained/checkpoint".into(),
            digest: "e".repeat(64),
            revision: "opaque-etag".into(),
        }
    }
    /// The owner's `SealPrepared`, appended: what a close closes over.
    fn seal_prepared(&self, owned: &SuffixOwned) -> contract::EventRef {
        self.ops()
            .append_suffix_event(
                owned,
                &contract::SuffixEvent::SealPrepared {
                    identity: self.identity(owned),
                    receipt: self.receipt(),
                },
            )
            .unwrap()
    }
    fn pending(&self, owned: &SuffixOwned) -> contract::SuffixEvent {
        contract::SuffixEvent::PendingClassification {
            identity: self.identity(owned),
            pending: contract::PendingClassification {
                rounds: vec![contract::VolumeRoundRef {
                    volume: "volume-1".into(),
                    round: "round-1".into(),
                    roster_revision: "roster-etag".into(),
                    inventory_revision: "inventory-etag".into(),
                    dependencies: vec![self.receipt()],
                }],
                reasons: vec![contract::PendingReason {
                    category: "Missing".into(),
                    subject: "volume-1".into(),
                }],
                evidence: vec![self.receipt()],
                unresolved_actions: vec![self.receipt()],
                checkpoint: self.receipt(),
            },
        }
    }

    /// Indexes `count` events raw, the way the capacity test does: each one
    /// the same pending classification, its payload stored under its digest.
    fn indexed(&self, owned: &SuffixOwned, count: usize) -> Vec<contract::EventRef> {
        let mut references: Vec<contract::EventRef> = Vec::new();
        for sequence in 1..=count as u64 {
            let payload = contract::EventPayload {
                schema: contract::EVENT_SCHEMA.into(),
                reference: contract::EventPosition {
                    sequence,
                    parent: references.last().map(|reference| reference.digest.clone()),
                },
                event: self.pending(owned),
            };
            let bytes = payload.encode().unwrap();
            let reference = contract::EventRef {
                sequence,
                parent: payload.reference.parent,
                digest: sha256_hex(&bytes),
            };
            self.memory.set_raw(
                &self
                    .ops()
                    .suffix_event_name(owned.operation_id(), &reference.digest),
                &bytes,
            );
            references.push(reference);
        }
        self.edit_journal(|journal| journal["suffix"]["events"] = json!(references));
        references
    }

    fn completion(&self, owned: &SuffixOwned) -> contract::SuffixCompletion {
        let contract::SuffixEvent::PendingClassification { pending, .. } = self.pending(owned)
        else {
            unreachable!()
        };
        contract::SuffixCompletion {
            schema: "vlite.transfer-suffix.completion.v1".into(),
            identity: self.identity(owned),
            startup: contract::StartupBinding {
                claim: self.receipt(),
                epoch: 2,
                writer: "writer".into(),
                nonce: "nonce".into(),
                first_head: Some(self.receipt()),
            },
            admission: self.receipt(),
            route: contract::RouteBinding {
                receipt: self.receipt(),
                generation: 3,
                route_digest: "a".repeat(64),
                plan_digest: "b".repeat(64),
            },
            reader_closed: self.receipt(),
            rounds: pending.rounds,
            quarantines: vec![self.receipt()],
        }
    }
}

#[test]
fn two_concurrent_resumers_have_one_acting_winner() {
    let lab = Arc::new(Lab::new());
    let predecessor = lab.predecessor();
    let barrier = Arc::new(Barrier::new(2));
    let grants = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = ["resume-a", "resume-b"]
        .into_iter()
        .map(|attempt| {
            let (lab, barrier, grants, predecessor) = (
                lab.clone(),
                barrier.clone(),
                grants.clone(),
                predecessor.clone(),
            );
            std::thread::spawn(move || {
                barrier.wait();
                match lab.claim(attempt, &predecessor) {
                    Ok(owned) => {
                        lab.ops().suffix_holds(&owned).unwrap();
                        grants.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(error) => {
                        assert_eq!(error.code, "actuator_fence_stale");
                        assert_eq!(
                            lab.claim(attempt, &predecessor).unwrap_err().code,
                            "actuator_fence_stale"
                        );
                    }
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(grants.load(Ordering::SeqCst), 1);
}

#[test]
fn unknown_claim_retries_same_attempt_and_finishes_high_water_readback() {
    for fault in [Fault::Before, Fault::After] {
        let lab = Lab::new();
        let predecessor = lab.predecessor();
        lab.memory.fault(Op::Put, "journal.json", fault, 0, 1);
        assert!(lab.claim("resume", &predecessor).is_err());
        if fault == Fault::After {
            assert_eq!(
                lab.claim("competitor", &predecessor).unwrap_err().code,
                "actuator_fence_stale"
            );
        }
        let owned = lab.claim("resume", &predecessor).unwrap();
        assert_eq!(owned.fence.epoch, predecessor.fence + 1);
        assert_eq!(
            lab.ops().read_mark(&lab.intent.operation_id).unwrap().0,
            owned.fence.epoch
        );
        lab.ops().suffix_holds(&owned).unwrap();
    }
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    lab.memory.fault(Op::Put, "fence.json", Fault::Refuse, 0, 1);
    assert!(lab.claim("resume", &predecessor).is_err());
    let owned = lab.claim("resume", &predecessor).unwrap();
    lab.ops().suffix_holds(&owned).unwrap();
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let memory = lab.memory.clone();
    lab.memory.hook(Op::Put, "fence.json", move || {
        memory.fault(Op::Get, "journal.json", Fault::Refuse, 0, 1);
    });
    assert!(lab.claim("resume", &predecessor).is_err());
}

/// DD-009 E7 item 8 (amendment 3 P3): a staged claim takes exactly the
/// attempt and fence `transfer-stage` printed. Any other fence refuses
/// `actuator_fence_stale` before anything is written, and so does a stage
/// whose attempt the predecessor already names.
#[test]
fn item8_a_staged_claim_takes_exactly_its_attempt_and_fence() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let before = lab.raw();
    for fence in [predecessor.fence, predecessor.fence + 2] {
        assert_eq!(
            lab.staged("stage-a", fence, &predecessor).unwrap_err().code,
            "actuator_fence_stale",
            "{fence}"
        );
        assert_eq!(lab.raw(), before);
    }
    let owned = lab
        .staged("stage-a", predecessor.fence + 1, &predecessor)
        .unwrap();
    assert_eq!(
        (owned.attempt(), owned.fence.epoch),
        ("stage-a", predecessor.fence + 1)
    );
    lab.ops().suffix_holds(&owned).unwrap();
    let next = lab.predecessor();
    let before = lab.raw();
    assert_eq!(
        lab.staged("stage-a", next.fence + 1, &next)
            .unwrap_err()
            .code,
        "actuator_fence_stale"
    );
    assert_eq!(lab.raw(), before);
    let successor = lab.staged("stage-b", next.fence + 1, &next).unwrap();
    assert_eq!(successor.fence.epoch, next.fence + 1);
    assert_eq!(
        lab.ops().suffix_holds(&owned).unwrap_err().code,
        "actuator_fence_stale"
    );
}

/// DD-009 E7 item 8: a staged claim never adopts a lost acknowledgement.
/// The same stage claimed again refuses `actuator_fence_stale`, where the
/// adopting claim settles that exact CAS, so two runs given one stage never
/// both hold its grant. After a write that applied but whose
/// acknowledgement was lost, the stage is spent; after one that never
/// applied, it is still claimable.
#[test]
fn item8_a_staged_claim_never_adopts_a_lost_acknowledgement() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let fence = predecessor.fence + 1;
    let owned = lab.staged("stage-a", fence, &predecessor).unwrap();
    let before = lab.raw();
    assert_eq!(
        lab.staged("stage-a", fence, &predecessor).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(lab.raw(), before);
    lab.ops().suffix_holds(&owned).unwrap();
    assert_eq!(
        lab.claim("stage-a", &predecessor).unwrap().fence.epoch,
        fence,
        "the adopting claim settles the same CAS"
    );
    for fault in [Fault::Before, Fault::After] {
        let lab = Lab::new();
        let predecessor = lab.predecessor();
        let fence = predecessor.fence + 1;
        lab.memory.fault(Op::Put, "journal.json", fault, 0, 1);
        assert!(lab.staged("stage-a", fence, &predecessor).is_err());
        let retried = lab.staged("stage-a", fence, &predecessor);
        if fault == Fault::After {
            assert_eq!(retried.unwrap_err().code, "actuator_fence_stale");
            assert_eq!(lab.predecessor().fence, fence, "the stage is spent");
        } else {
            lab.ops().suffix_holds(&retried.unwrap()).unwrap();
        }
    }
}

/// DD-009 E7 item 8 (S3's B4 review F1): a staged claim never claims a
/// cancelled transfer. Cancellation requested before the claim, or between
/// the claim's first read and its CAS, refuses `operation_cancelled` before
/// anything is written: the journal and the mark are unchanged, and the
/// attempt settling the cancellation keeps its grant and settles (ruling
/// D5's adopting claim is unchanged).
#[test]
fn item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler() {
    let mark = |lab: &Lab| lab.ops().read_mark(&lab.intent.operation_id).unwrap().0;
    let lab = Lab::new();
    lab.objects
        .update(NOW, |snapshot| {
            snapshot.request_cancel(TENANT, &lab.intent.operation_id, NOW)
        })
        .unwrap();
    let settler = lab.claim("settler", &lab.predecessor()).unwrap();
    assert!(settler.cancellation_requested());
    let predecessor = lab.predecessor();
    let (raw, raised) = (lab.raw(), mark(&lab));
    let error = lab
        .staged("stage-a", predecessor.fence + 1, &predecessor)
        .unwrap_err();
    assert_eq!(error.code, "operation_cancelled", "{}", error.message);
    assert_eq!(lab.raw(), raw, "nothing written");
    assert_eq!(mark(&lab), raised, "the mark is unchanged");
    let bound = contract::SuffixEvent::LandedBound {
        identity: lab.identity(&settler),
        receipt: lab.receipt(),
    };
    assert_eq!(
        lab.ops()
            .append_suffix_event(&settler, &bound)
            .unwrap()
            .sequence,
        1,
        "the settler keeps its grant"
    );

    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let (raw, raised) = (lab.raw(), mark(&lab));
    let memory = lab.memory.clone();
    let operation = lab.intent.operation_id.clone();
    lab.memory.hook(Op::Get, "journal.json", move || {
        Objects::new(memory, CONTROL)
            .update(NOW, |snapshot| {
                snapshot.request_cancel(TENANT, &operation, NOW)
            })
            .unwrap();
    });
    let error = lab
        .staged("stage-a", predecessor.fence + 1, &predecessor)
        .unwrap_err();
    assert_eq!(error.code, "operation_cancelled", "{}", error.message);
    assert_eq!(lab.raw(), raw, "nothing written");
    assert_eq!(mark(&lab), raised, "the mark is unchanged");
    let settler = lab.claim("settler", &predecessor).unwrap();
    assert!(settler.cancellation_requested());
}

#[test]
fn suffix_claim_requires_exact_landed_transfer() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let before = lab.raw();
    let mut other = lab.intent.clone();
    other.payload = Payload::Retire {
        tenant_id: TENANT.into(),
        expected_receipt: "a".repeat(64),
        reason: "retire".into(),
        data_disposition: DataDisposition::Retain,
    };
    assert!(
        lab.ops()
            .claim_suffix(&lab.objects, &other, "resume", &lab.landed, &predecessor)
            .is_err()
    );
    let foreign = Lab::build("other", false);
    assert!(
        lab.ops()
            .claim_suffix(
                &lab.objects,
                &lab.intent,
                "resume",
                &foreign.landed,
                &predecessor
            )
            .is_err()
    );
    assert_eq!(lab.raw(), before);
    let owned = lab.claim("resume", &predecessor).unwrap();
    let state = lab
        .ops()
        .journal(&lab.intent.operation_id)
        .unwrap()
        .suffix
        .unwrap();
    let next = lab.claim("resume-next", &lab.predecessor()).unwrap();
    assert_eq!(
        lab.ops()
            .journal(&lab.intent.operation_id)
            .unwrap()
            .suffix
            .unwrap(),
        state
    );
    assert_eq!(
        lab.ops().suffix_holds(&owned).unwrap_err().code,
        "actuator_fence_stale"
    );
    lab.ops().suffix_holds(&next).unwrap();
    for field in ["transfer_receipt", "phase_two_id", "lifecycle_generation"] {
        let lab = Lab::new();
        lab.claim("resume", &lab.predecessor()).unwrap();
        lab.edit_journal(|journal| {
            journal["suffix"][field] = if field == "lifecycle_generation" {
                json!(99)
            } else {
                json!("f".repeat(64))
            }
        });
        let before = lab.raw();
        assert!(lab.claim("next", &lab.predecessor()).is_err());
        assert_eq!(lab.raw(), before);
    }
    let headless = Lab::build("headless", true);
    let before = headless.raw();
    assert!(headless.claim("resume", &headless.predecessor()).is_err());
    assert_eq!(headless.raw(), before);
    for edit in 0..4 {
        let lab = Lab::new();
        let predecessor = lab.predecessor();
        let before = lab.raw();
        let mut control: Value = serde_json::from_slice(&lab.memory.raw(CONTROL).unwrap()).unwrap();
        match edit {
            0 => control["lifecycle"][0]["slot"]["operation_id"] = "f".repeat(32).into(),
            1 => control["lifecycle"][0]["slot"]["kind"] = "retire".into(),
            2 => control["lifecycle"][0]["generation"] = 99.into(),
            _ => control["lifecycle"] = json!([]),
        }
        lab.memory
            .set_raw(CONTROL, &serde_json::to_vec(&control).unwrap());
        assert!(
            lab.claim("resume", &predecessor).is_err(),
            "slot edit {edit}"
        );
        assert_eq!(lab.raw(), before);
    }
}

#[test]
fn pending_classification_survives_restart_and_holds_exact_custody() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let control = lab.memory.raw(CONTROL).unwrap();
    let event = lab.pending(&owned);
    let reference = lab.ops().append_suffix_event(&owned, &event).unwrap();
    let fresh = Operations::new(lab.memory.clone(), PREFIX);
    let log = fresh.read_suffix_events(&lab.intent.operation_id).unwrap();
    assert_eq!(log.references, vec![reference]);
    assert_eq!(log.events[0].event, event);
    assert_eq!(lab.memory.raw(CONTROL).unwrap(), control);
    for fault in [Fault::Before, Fault::After] {
        let lab = Lab::new();
        let owned = lab.claim("resume", &lab.predecessor()).unwrap();
        lab.memory.fault(Op::Put, "suffix-events/", fault, 0, 1);
        if fault == Fault::After {
            lab.memory
                .fault(Op::Put, "journal.json", Fault::Before, 0, 1);
        }
        assert!(
            lab.ops()
                .append_suffix_event(&owned, &lab.pending(&owned))
                .is_err()
        );
        assert!(
            lab.ops()
                .read_suffix_events(&lab.intent.operation_id)
                .unwrap()
                .events
                .is_empty()
        );
    }
}

#[test]
fn pre_e0_four_field_suffix_state_still_reads() {
    let state = json!({
        "schema": "vlite.tenant-deployment.transfer-suffix.v1", "phase_two_id": "phase-two",
        "lifecycle_generation": 1, "transfer_receipt": "a".repeat(64),
    });
    let decoded: SuffixState = serde_json::from_value(state.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), state);
    let lab = Lab::new();
    lab.edit_journal(|journal| {
        journal["suffix"] = json!({
            "schema": SUFFIX_SCHEMA, "phase_two_id": lab.landed.phase_two_id(),
            "lifecycle_generation": 1, "transfer_receipt": lab.landed.receipt(),
        })
    });
    let fresh = Operations::new(lab.memory.clone(), PREFIX);
    assert!(
        fresh
            .journal(&lab.intent.operation_id)
            .unwrap()
            .suffix
            .is_some()
    );
    assert!(
        fresh
            .read_suffix_events(&lab.intent.operation_id)
            .unwrap()
            .events
            .is_empty()
    );
}

#[test]
fn cancelled_suffix_settles_but_never_acts() {
    let lab = Lab::new();
    lab.objects
        .update(NOW, |snapshot| {
            snapshot.request_cancel(TENANT, &lab.intent.operation_id, NOW)
        })
        .unwrap();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    assert!(owned.cancellation_requested());
    assert!(lab.ops().suffix_holds(&owned).is_err());
    lab.ops()
        .append_suffix_event(&owned, &lab.pending(&owned))
        .unwrap();
    let settling = contract::SuffixEvent::HandoffConfirmed {
        identity: lab.identity(&owned),
        receipt: lab.receipt(),
    };
    lab.ops().append_suffix_event(&owned, &settling).unwrap();
    for event in [
        contract::SuffixEvent::ReaderPlanPrepared {
            identity: lab.identity(&owned),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::QuarantineCommitted {
            identity: lab.identity(&owned),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::SealPrepared {
            identity: lab.identity(&owned),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::CompletionResolved {
            identity: lab.identity(&owned),
            completion: Box::new(lab.completion(&owned)),
        },
    ] {
        assert!(lab.ops().append_suffix_event(&owned, &event).is_err());
    }
    assert!(
        lab.ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &never_sealed()
            )
            .is_err()
    );
    assert_eq!(
        lab.ops()
            .read_suffix_events(&lab.intent.operation_id)
            .unwrap()
            .events
            .len(),
        2
    );
    assert!(matches!(
        lab.objects
            .read()
            .unwrap()
            .0
            .lifecycle(TENANT)
            .unwrap()
            .slot,
        Slot::Reserved { .. }
    ));
}

#[test]
fn closed_suffix_refuses_further_events_and_claims() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let completion = ResolvedSuffixCompletion::for_test("a".repeat(64));
    let sealed = lab.seal_prepared(&owned);
    lab.ops()
        .close_transfer_suffix(&owned, &completion, &sealed)
        .unwrap();
    let journal = lab.ops().journal(&lab.intent.operation_id).unwrap();
    assert!(journal.closed);
    assert_eq!(
        journal.suffix.unwrap().completion_digest.as_deref(),
        Some(completion.digest())
    );
    assert!(
        lab.ops()
            .close_transfer_suffix(&owned, &completion, &sealed)
            .is_err()
    );
    assert!(
        lab.ops()
            .append_suffix_event(&owned, &lab.pending(&owned))
            .is_err()
    );
    assert!(lab.claim("next", &lab.predecessor()).is_err());
}

#[test]
fn expected_fence_is_compared_even_when_owner_and_generation_match() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    lab.edit_journal(|journal| journal["fence"] = json!(predecessor.fence + 2));
    let before = lab.raw();
    assert_eq!(
        lab.claim("resume", &predecessor).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(lab.raw(), before);
}

#[test]
fn pending_invalid_and_capacity_refusals_do_not_write_payloads() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    for edit in 0..4 {
        let mut event = lab.pending(&owned);
        let contract::SuffixEvent::PendingClassification { pending, .. } = &mut event else {
            unreachable!()
        };
        match edit {
            0 => pending.reasons[0].category = "Unknown".into(),
            1 => pending.reasons.clear(),
            2 => {
                pending.evidence = vec![
                    contract::ReceiptRef {
                        locator: "x".repeat(1024),
                        ..lab.receipt()
                    };
                    128
                ]
            }
            _ => pending.rounds.clear(),
        }
        let before = lab.raw();
        let names = lab.memory.names();
        assert!(lab.ops().append_suffix_event(&owned, &event).is_err());
        assert_eq!(lab.raw(), before);
        assert_eq!(lab.memory.names(), names);
    }
    let mut references: Vec<contract::EventRef> = Vec::new();
    for sequence in 1..=contract::MAX_EVENTS {
        let payload = contract::EventPayload {
            schema: contract::EVENT_SCHEMA.into(),
            reference: contract::EventPosition {
                sequence: sequence as u64,
                parent: references.last().map(|reference| reference.digest.clone()),
            },
            event: lab.pending(&owned),
        };
        let bytes = payload.encode().unwrap();
        let reference = contract::EventRef {
            sequence: sequence as u64,
            parent: payload.reference.parent,
            digest: sha256_hex(&bytes),
        };
        lab.memory.set_raw(
            &lab.ops()
                .suffix_event_name(owned.operation_id(), &reference.digest),
            &bytes,
        );
        references.push(reference);
    }
    lab.edit_journal(|journal| journal["suffix"]["events"] = json!(references));
    let before = lab.raw();
    let names = lab.memory.names();
    let next = contract::SuffixEvent::LandedBound {
        identity: lab.identity(&owned),
        receipt: lab.receipt(),
    };
    assert_eq!(
        lab.ops()
            .append_suffix_event(&owned, &next)
            .unwrap_err()
            .code,
        "suffix_capacity"
    );
    assert_eq!(lab.raw(), before);
    assert_eq!(lab.memory.names(), names);
}

#[test]
fn indexed_events_verify_digests_sequence_parents_and_missing_payloads() {
    for edit in 0..5 {
        let lab = Lab::new();
        let owned = lab.claim("resume", &lab.predecessor()).unwrap();
        lab.ops()
            .append_suffix_event(&owned, &lab.pending(&owned))
            .unwrap();
        let event = contract::SuffixEvent::LandedBound {
            identity: lab.identity(&owned),
            receipt: lab.receipt(),
        };
        let reference = lab.ops().append_suffix_event(&owned, &event).unwrap();
        let name = lab
            .ops()
            .suffix_event_name(owned.operation_id(), &reference.digest);
        match edit {
            0 => lab.memory.remove(&name),
            1 => lab.memory.set_raw(&name, b"{}"),
            2 => lab.edit_journal(|journal| {
                journal["suffix"]["events"][1]["parent"] = json!("f".repeat(64))
            }),
            3 | 4 => {
                let mut payload: Value =
                    serde_json::from_slice(&lab.memory.raw(&name).unwrap()).unwrap();
                if edit == 3 {
                    payload["reference"]["sequence"] = 7.into();
                } else {
                    payload["reference"]["parent"] = "f".repeat(64).into();
                }
                let bytes = serde_json::to_vec(&payload).unwrap();
                let digest = sha256_hex(&bytes);
                lab.memory.set_raw(
                    &lab.ops().suffix_event_name(owned.operation_id(), &digest),
                    &bytes,
                );
                lab.edit_journal(|journal| {
                    journal["suffix"]["events"][1]["digest"] = json!(digest)
                });
            }
            _ => unreachable!(),
        }
        assert!(
            lab.ops().read_suffix_events(owned.operation_id()).is_err(),
            "chain edit {edit}"
        );
        assert!(
            lab.ops()
                .append_suffix_event(&owned, &lab.pending(&owned))
                .is_err()
        );
    }
}

#[test]
fn unindexed_payload_is_not_an_event_and_ambiguous_index_retries_once() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let payload = contract::EventPayload {
        schema: contract::EVENT_SCHEMA.into(),
        reference: contract::EventPosition {
            sequence: 1,
            parent: None,
        },
        event: lab.pending(&owned),
    };
    let bytes = payload.encode().unwrap();
    lab.memory.set_raw(
        &lab.ops()
            .suffix_event_name(owned.operation_id(), &sha256_hex(&bytes)),
        &bytes,
    );
    assert!(
        lab.ops()
            .read_suffix_events(owned.operation_id())
            .unwrap()
            .events
            .is_empty()
    );
    lab.memory
        .fault(Op::Put, "journal.json", Fault::After, 0, 1);
    assert!(
        lab.ops()
            .append_suffix_event(&owned, &payload.event)
            .is_err()
    );
    let reference = lab
        .ops()
        .append_suffix_event(&owned, &payload.event)
        .unwrap();
    assert_eq!(reference.sequence, 1);
    assert_eq!(
        lab.ops()
            .read_suffix_events(owned.operation_id())
            .unwrap()
            .events
            .len(),
        1
    );
    let state = lab
        .ops()
        .journal(owned.operation_id())
        .unwrap()
        .suffix
        .unwrap();
    let next = lab.claim("next", &lab.predecessor()).unwrap();
    assert_eq!(
        lab.ops()
            .journal(owned.operation_id())
            .unwrap()
            .suffix
            .unwrap(),
        state
    );
    assert_eq!(
        lab.ops()
            .read_suffix_events(owned.operation_id())
            .unwrap()
            .events
            .len(),
        1
    );
    assert!(
        lab.ops()
            .append_suffix_event(&owned, &payload.event)
            .is_err()
    );
    assert!(
        lab.ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &never_sealed()
            )
            .is_err()
    );
    lab.ops().suffix_holds(&next).unwrap();
}

#[test]
fn uncertain_prefix_action_prevents_suffix_close() {
    let lab = Lab::new();
    lab.edit_journal(|journal| journal["steps"][0]["outcome"] = json!({"state": "uncertain"}));
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let before = lab.raw();
    assert_eq!(
        lab.ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &never_sealed()
            )
            .unwrap_err()
            .code,
        "prior_action_unknown"
    );
    assert_eq!(lab.raw(), before);
}

/// E1 review F2: a suffix holds at most 256 events, a literal bound pinned
/// on its own. With 255 indexed, a 256th is appended. With 256, a distinct
/// 257th refuses `suffix_capacity` and writes nothing. A journal that
/// indexes 257 does not read.
#[test]
fn review_f2_a_suffix_holds_at_most_256_events() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    lab.indexed(&owned, 255);
    let landed = contract::SuffixEvent::LandedBound {
        identity: lab.identity(&owned),
        receipt: lab.receipt(),
    };
    assert_eq!(
        lab.ops()
            .append_suffix_event(&owned, &landed)
            .unwrap()
            .sequence,
        256
    );
    let before = lab.raw();
    let names = lab.memory.names();
    let handoff = contract::SuffixEvent::HandoffConfirmed {
        identity: lab.identity(&owned),
        receipt: lab.receipt(),
    };
    assert_eq!(
        lab.ops()
            .append_suffix_event(&owned, &handoff)
            .unwrap_err()
            .code,
        "suffix_capacity"
    );
    assert_eq!(lab.raw(), before);
    assert_eq!(lab.memory.names(), names);

    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    lab.indexed(&owned, 257);
    assert!(lab.ops().read_suffix_events(owned.operation_id()).is_err());
}

/// E1 review F3: E0's suffix state, byte for byte. The golden (193 bytes,
/// with no newline) keeps its four fields' order and omits both optional
/// fields while they are unset. Once set, each optional field has its exact
/// encoding after them.
#[test]
fn review_f3_legacy_suffix_state_round_trips_byte_exact() {
    let legacy = concat!(
        r#"{"schema":"vlite.tenant-deployment.transfer-suffix.v1","phase_two_id":"phase-two","#,
        r#""lifecycle_generation":1,"transfer_receipt":"#,
        r#""aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#
    );
    assert_eq!(legacy.len(), 193);
    assert_eq!(
        sha256_hex(legacy.as_bytes()),
        "bfab26636c55620d63373a8b95a5c5764e53242951e8f5b34e55aa7fb5c3138e"
    );
    let open = &legacy[..legacy.len() - 1];
    let events = format!(
        r#""events":[{{"sequence":1,"digest":"{}","parent":null}}]"#,
        "b".repeat(64)
    );
    let closed = format!(r#""completion_digest":"{}""#, "c".repeat(64));
    for golden in [
        legacy.to_owned(),
        format!("{open},{events}}}"),
        format!("{open},{closed}}}"),
        format!("{open},{events},{closed}}}"),
    ] {
        let state: SuffixState = serde_json::from_slice(golden.as_bytes()).unwrap();
        assert_eq!(
            serde_json::to_vec(&state).unwrap(),
            golden.as_bytes(),
            "{golden}"
        );
    }
}

/// E1 review F4: only the exact generation the claim produced settles an
/// ambiguous claim. Once the owner appended an event, the journal's
/// generation moved on, and a retry of the original claim with its
/// predecessor refuses `actuator_fence_stale` and writes nothing.
#[test]
fn review_f4_an_ambiguous_claim_retry_needs_the_exact_resulting_generation() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let owned = lab.claim("resume", &predecessor).unwrap();
    lab.ops()
        .append_suffix_event(&owned, &lab.pending(&owned))
        .unwrap();
    let before = lab.raw();
    assert_eq!(
        lab.claim("resume", &predecessor).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(lab.raw(), before);
}

/// E1 review F5 (ruling D5): the grant carries the cancellation found by its
/// final read of the slot. A cancellation requested during the claim's
/// journal write, after the claim's earlier reads found none, is captured,
/// and the grant cannot act.
#[test]
fn review_f5_a_claim_captures_cancellation_at_its_final_read() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let memory = lab.memory.clone();
    let operation = lab.intent.operation_id.clone();
    lab.memory.hook(Op::Put, "journal.json", move || {
        Objects::new(memory, CONTROL)
            .update(NOW, |snapshot| {
                snapshot.request_cancel(TENANT, &operation, NOW)
            })
            .unwrap();
    });
    let owned = lab.claim("resume", &predecessor).unwrap();
    assert!(owned.cancellation_requested());
    assert_eq!(
        lab.ops().suffix_holds(&owned).unwrap_err().code,
        "operation_cancelled"
    );
    let acting = contract::SuffixEvent::ReaderPlanPrepared {
        identity: lab.identity(&owned),
        receipt: lab.receipt(),
    };
    assert_eq!(
        lab.ops()
            .append_suffix_event(&owned, &acting)
            .unwrap_err()
            .code,
        "operation_cancelled"
    );
}

/// E1 review F5 (ruling D5): under a cancellation the grant captured, all
/// nine settling events append, `RouteObserved` included. The four acting
/// ones refuse (`cancelled_suffix_settles_but_never_acts`).
#[test]
fn review_f5_a_cancelled_owner_appends_all_nine_settling_events() {
    let lab = Lab::new();
    lab.objects
        .update(NOW, |snapshot| {
            snapshot.request_cancel(TENANT, &lab.intent.operation_id, NOW)
        })
        .unwrap();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    assert!(owned.cancellation_requested());
    let identity = lab.identity(&owned);
    let completion = lab.completion(&owned);
    let settling = [
        contract::SuffixEvent::LandedBound {
            identity: identity.clone(),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::HandoffConfirmed {
            identity: identity.clone(),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::ClaimObserved {
            identity: identity.clone(),
            startup: contract::StartupBinding {
                first_head: None,
                ..completion.startup.clone()
            },
        },
        contract::SuffixEvent::FirstHeadObserved {
            identity: identity.clone(),
            startup: completion.startup.clone(),
        },
        contract::SuffixEvent::AdmissionConfirmed {
            identity: identity.clone(),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::RouteObserved {
            identity: identity.clone(),
            route: completion.route.clone(),
        },
        contract::SuffixEvent::ReaderClosed {
            identity: identity.clone(),
            receipt: lab.receipt(),
        },
        contract::SuffixEvent::RoundClosed {
            identity: identity.clone(),
            round: completion.rounds[0].clone(),
        },
        lab.pending(&owned),
    ];
    for (index, event) in settling.iter().enumerate() {
        assert!(event.settling(), "{index}: {event:?}");
        let reference = lab.ops().append_suffix_event(&owned, event).unwrap();
        assert_eq!(reference.sequence, index as u64 + 1, "{index}: {event:?}");
    }
}

/// E1 review F6: the close reads its journal back and refuses unless it
/// holds exactly the completion's digest. Its write lands, then the read
/// after it finds another digest, none, or bytes that do not parse.
#[test]
fn review_f6_close_refuses_a_readback_without_its_exact_completion_digest() {
    for variant in ["another digest", "no digest", "unreadable"] {
        let lab = Lab::new();
        let owned = lab.claim("resume", &lab.predecessor()).unwrap();
        let sealed = lab.seal_prepared(&owned);
        let name = lab.ops().name(&lab.intent.operation_id, "journal.json");
        let memory = lab.memory.clone();
        lab.memory.hook(Op::Put, "journal.json", move || {
            let store = memory.clone();
            memory.hook(Op::Get, "journal.json", move || {
                let mut journal: Value =
                    serde_json::from_slice(&store.raw(&name).unwrap()).unwrap();
                let state = journal["suffix"].as_object_mut().unwrap();
                let bytes = match variant {
                    "another digest" => {
                        state.insert("completion_digest".into(), json!("f".repeat(64)));
                        serde_json::to_vec(&journal).unwrap()
                    }
                    "no digest" => {
                        state.remove("completion_digest");
                        serde_json::to_vec(&journal).unwrap()
                    }
                    _ => b"{".to_vec(),
                };
                store.set_raw(&name, &bytes);
            });
        });
        let error = lab
            .ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &sealed,
            )
            .unwrap_err();
        if variant != "unreadable" {
            assert_eq!(error.code, "operation_indeterminate", "{variant}");
        }
    }
}

#[path = "e1_review_tests.rs"]
mod e1_review;
