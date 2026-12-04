use super::*;

fn payload(event: contract::SuffixEvent) -> contract::EventPayload {
    contract::EventPayload {
        schema: contract::EVENT_SCHEMA.into(),
        reference: contract::EventPosition {
            sequence: 1,
            parent: None,
        },
        event,
    }
}

fn pending_mut(event: &mut contract::SuffixEvent) -> &mut contract::PendingClassification {
    let contract::SuffixEvent::PendingClassification { pending, .. } = event else {
        unreachable!()
    };
    pending
}

fn assert_rejected_without_writes(lab: &Lab, owned: &SuffixOwned, event: &contract::SuffixEvent) {
    let before: Vec<_> = lab
        .memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = lab.memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect();
    let writes = Arc::new(AtomicUsize::new(0));
    let observed = writes.clone();
    lab.memory.hook(Op::Put, "", move || {
        observed.fetch_add(1, Ordering::SeqCst);
    });
    assert!(lab.ops().append_suffix_event(owned, event).is_err());
    lab.memory.hook(Op::Put, "", || {});
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    let after: Vec<_> = lab
        .memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = lab.memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect();
    assert_eq!(after, before);
}

fn assert_codec_boundary(event: contract::SuffixEvent, accepted: bool) {
    let payload = payload(event);
    let bytes = serde_json::to_vec(&payload).unwrap();
    assert_eq!(payload.encode().is_ok(), accepted);
    let decoded = contract::EventPayload::decode(&bytes);
    assert_eq!(decoded.is_ok(), accepted);
    if accepted {
        assert_eq!(decoded.unwrap(), payload);
        assert_eq!(payload.encode().unwrap(), bytes);
    }
}

#[test]
fn review_text_limit_is_literal_2048_bytes() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let mut event = lab.pending(&owned);
    pending_mut(&mut event).reasons[0].subject = "\u{e9}".repeat(1024);
    assert_eq!(pending_mut(&mut event).reasons[0].subject.len(), 2048);
    assert_codec_boundary(event.clone(), true);
    lab.ops().append_suffix_event(&owned, &event).unwrap();
    pending_mut(&mut event).reasons[0].subject.push('x');
    assert_eq!(pending_mut(&mut event).reasons[0].subject.len(), 2049);
    assert_codec_boundary(event.clone(), false);
    assert_rejected_without_writes(&lab, &owned, &event);
}

#[test]
fn review_reference_limit_is_literal_128_entries() {
    for field in [
        "rounds",
        "reasons",
        "evidence",
        "unresolved_actions",
        "dependencies",
        "completion_rounds",
        "quarantines",
    ] {
        let lab = Lab::new();
        let owned = lab.claim("resume", &lab.predecessor()).unwrap();
        for count in [128, 129] {
            let mut event = lab.pending(&owned);
            let pending = pending_mut(&mut event);
            match field {
                "rounds" => pending.rounds = vec![pending.rounds[0].clone(); count],
                "reasons" => pending.reasons = vec![pending.reasons[0].clone(); count],
                "evidence" => pending.evidence = vec![lab.receipt(); count],
                "unresolved_actions" => pending.unresolved_actions = vec![lab.receipt(); count],
                "dependencies" => pending.rounds[0].dependencies = vec![lab.receipt(); count],
                "completion_rounds" | "quarantines" => {
                    let mut completion = lab.completion(&owned);
                    // Keep the paired vectors and unique-volume rule valid, so
                    // only the reference bound can refuse this completion.
                    completion.rounds = (0..count)
                        .map(|index| contract::VolumeRoundRef {
                            volume: format!("volume-{index}"),
                            dependencies: Vec::new(),
                            ..completion.rounds[0].clone()
                        })
                        .collect();
                    completion.quarantines = vec![lab.receipt(); count];
                    event = contract::SuffixEvent::CompletionResolved {
                        identity: lab.identity(&owned),
                        completion: Box::new(completion),
                    };
                }
                _ => unreachable!(),
            }
            assert!(
                serde_json::to_vec(&payload(event.clone())).unwrap().len() < 65536,
                "{field}: the byte bound must not mask the reference bound"
            );
            assert_codec_boundary(event.clone(), count == 128);
            if count == 128 {
                lab.ops().append_suffix_event(&owned, &event).unwrap();
            } else {
                assert_rejected_without_writes(&lab, &owned, &event);
            }
        }
    }
}

fn event_with_encoded_size(lab: &Lab, owned: &SuffixOwned, size: usize) -> contract::SuffixEvent {
    let mut event = lab.pending(owned);
    pending_mut(&mut event).evidence = vec![
        contract::ReceiptRef {
            locator: "x".into(),
            ..lab.receipt()
        };
        32
    ];
    let base = serde_json::to_vec(&payload(event.clone())).unwrap().len();
    let mut remaining = size.checked_sub(base).unwrap();
    for receipt in &mut pending_mut(&mut event).evidence {
        let extra = remaining.min(2047);
        receipt.locator.push_str(&"x".repeat(extra));
        remaining -= extra;
    }
    assert_eq!(remaining, 0);
    assert_eq!(
        serde_json::to_vec(&payload(event.clone())).unwrap().len(),
        size
    );
    event
}

#[test]
fn review_byte_limit_is_literal_65536_bytes() {
    // A fresh journal keeps sequence/parent overhead identical to the codec
    // fixture, including for the rejected append.
    for size in [65536, 65537] {
        let lab = Lab::new();
        let owned = lab.claim("resume", &lab.predecessor()).unwrap();
        let event = event_with_encoded_size(&lab, &owned, size);
        assert_codec_boundary(event.clone(), size == 65536);
        if size == 65536 {
            lab.ops().append_suffix_event(&owned, &event).unwrap();
            let mut padded = payload(event).encode().unwrap();
            padded.push(b' ');
            assert_eq!(padded.len(), 65537);
            assert!(contract::EventPayload::decode(&padded).is_err());
        } else {
            assert_rejected_without_writes(&lab, &owned, &event);
        }
    }
}

#[test]
fn review_event_limit_is_literal_256_entries() {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let mut references: Vec<contract::EventRef> = Vec::new();
    for sequence in 1..=255 {
        let mut event = lab.pending(&owned);
        pending_mut(&mut event).reasons[0].subject = format!("event-{sequence}");
        let payload = contract::EventPayload {
            reference: contract::EventPosition {
                sequence,
                parent: references.last().map(|reference| reference.digest.clone()),
            },
            ..payload(event)
        };
        let bytes = payload.encode().unwrap();
        assert_eq!(contract::EventPayload::decode(&bytes).unwrap(), payload);
        let reference = contract::EventRef {
            sequence,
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
    let mut event = lab.pending(&owned);
    pending_mut(&mut event).reasons[0].subject = "event-256".into();
    let last = lab.ops().append_suffix_event(&owned, &event).unwrap();
    assert_eq!(last.sequence, 256);
    references.push(last);
    assert_eq!(
        lab.ops()
            .read_suffix_events(owned.operation_id())
            .unwrap()
            .events
            .len(),
        256
    );
    pending_mut(&mut event).reasons[0].subject = "event-257".into();
    assert_rejected_without_writes(&lab, &owned, &event);

    let payload = contract::EventPayload {
        reference: contract::EventPosition {
            sequence: 257,
            parent: references.last().map(|reference| reference.digest.clone()),
        },
        ..payload(event)
    };
    let bytes = payload.encode().unwrap();
    assert_eq!(contract::EventPayload::decode(&bytes).unwrap(), payload);
    let reference = contract::EventRef {
        sequence: 257,
        parent: payload.reference.parent,
        digest: sha256_hex(&bytes),
    };
    lab.memory.set_raw(
        &lab.ops()
            .suffix_event_name(owned.operation_id(), &reference.digest),
        &bytes,
    );
    references.push(reference);
    lab.edit_journal(|journal| journal["suffix"]["events"] = json!(references));
    assert!(lab.ops().read_suffix_events(owned.operation_id()).is_err());
}

#[test]
fn review_legacy_suffix_roundtrip_is_byte_exact() {
    let golden = br#"{"schema":"vlite.tenant-deployment.transfer-suffix.v1","phase_two_id":"phase-two","lifecycle_generation":1,"transfer_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
    assert_eq!(golden.len(), 193);
    assert_eq!(
        sha256_hex(golden),
        "bfab26636c55620d63373a8b95a5c5764e53242951e8f5b34e55aa7fb5c3138e"
    );
    let decoded: SuffixState = serde_json::from_slice(golden).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap(), golden);
    for (events, completion_digest, ending) in [
        (
            Some(vec![contract::EventRef {
                sequence: 1,
                digest: "b".repeat(64),
                parent: None,
            }]),
            None,
            r#","events":[{"sequence":1,"digest":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","parent":null}]}"#,
        ),
        (
            None,
            Some("c".repeat(64)),
            r#","completion_digest":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}"#,
        ),
        (
            Some(Vec::new()),
            Some("c".repeat(64)),
            r#","events":[],"completion_digest":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"}"#,
        ),
    ] {
        let state = SuffixState {
            events,
            completion_digest,
            ..decoded.clone()
        };
        let expected = [&golden[..golden.len() - 1], ending.as_bytes()].concat();
        assert_eq!(serde_json::to_vec(&state).unwrap(), expected);
        assert_eq!(
            serde_json::from_slice::<SuffixState>(&expected).unwrap(),
            state
        );
    }
}

#[test]
fn review_ambiguous_retry_requires_exact_resulting_generation() {
    let lab = Lab::new();
    let predecessor = lab.predecessor();
    let owned = lab.claim("resume-a", &predecessor).unwrap();
    lab.ops()
        .append_suffix_event(&owned, &lab.pending(&owned))
        .unwrap();
    let before = lab.raw();
    assert_eq!(
        lab.claim("resume-a", &predecessor).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(lab.raw(), before);
}

#[test]
fn review_claim_captures_cancellation_at_readback() {
    let lab = Lab::new();
    let memory = lab.memory.clone();
    let operation_id = lab.intent.operation_id.clone();
    lab.memory.hook(Op::Put, "journal.json", move || {
        Objects::new(memory, CONTROL)
            .update(NOW, |snapshot| {
                snapshot.request_cancel(TENANT, &operation_id, NOW)
            })
            .unwrap();
    });
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    assert!(owned.cancellation_requested());
    assert_eq!(
        lab.ops().suffix_holds(&owned).unwrap_err().code,
        "operation_cancelled"
    );
}

fn cancelled_owner(lab: &Lab) -> SuffixOwned {
    lab.objects
        .update(NOW, |snapshot| {
            snapshot.request_cancel(TENANT, &lab.intent.operation_id, NOW)
        })
        .unwrap();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    assert!(owned.cancellation_requested());
    owned
}

#[test]
fn review_cancelled_route_observation_remains_appendable() {
    let lab = Lab::new();
    let owned = cancelled_owner(&lab);
    let event = contract::SuffixEvent::RouteObserved {
        identity: lab.identity(&owned),
        route: lab.completion(&owned).route,
    };
    let reference = lab.ops().append_suffix_event(&owned, &event).unwrap();
    let log = lab.ops().read_suffix_events(owned.operation_id()).unwrap();
    assert_eq!(log.references, vec![reference]);
    assert_eq!(log.events[0].event, event);
}

#[test]
fn review_cancelled_owner_appends_all_nine_settling_variants_and_refuses_acting() {
    let lab = Lab::new();
    let owned = cancelled_owner(&lab);
    let identity = lab.identity(&owned);
    let receipt = lab.receipt();
    let completion = lab.completion(&owned);
    let events = [
        contract::SuffixEvent::LandedBound {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::HandoffConfirmed {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::ClaimObserved {
            identity: identity.clone(),
            startup: completion.startup.clone(),
        },
        contract::SuffixEvent::FirstHeadObserved {
            identity: identity.clone(),
            startup: completion.startup.clone(),
        },
        contract::SuffixEvent::AdmissionConfirmed {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::RouteObserved {
            identity: identity.clone(),
            route: completion.route.clone(),
        },
        contract::SuffixEvent::ReaderClosed {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::RoundClosed {
            identity: identity.clone(),
            round: completion.rounds[0].clone(),
        },
        lab.pending(&owned),
    ];
    let control = lab.memory.raw(CONTROL).unwrap();
    for (index, event) in events.iter().enumerate() {
        assert_codec_boundary(event.clone(), true);
        assert_eq!(
            lab.ops()
                .append_suffix_event(&owned, event)
                .unwrap()
                .sequence,
            index as u64 + 1
        );
    }
    let log = lab.ops().read_suffix_events(owned.operation_id()).unwrap();
    assert_eq!(
        log.events
            .into_iter()
            .map(|payload| payload.event)
            .collect::<Vec<_>>(),
        events
    );
    for event in [
        contract::SuffixEvent::ReaderPlanPrepared {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::QuarantineCommitted {
            identity: identity.clone(),
            receipt: receipt.clone(),
        },
        contract::SuffixEvent::CompletionResolved {
            identity: identity.clone(),
            completion: Box::new(completion),
        },
        contract::SuffixEvent::SealPrepared { identity, receipt },
    ] {
        assert_codec_boundary(event.clone(), true);
        assert_eq!(
            lab.ops()
                .append_suffix_event(&owned, &event)
                .unwrap_err()
                .code,
            "operation_cancelled"
        );
        assert_rejected_without_writes(&lab, &owned, &event);
    }
    assert_eq!(
        lab.ops().suffix_holds(&owned).unwrap_err().code,
        "operation_cancelled"
    );
    assert_eq!(
        lab.ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &never_sealed()
            )
            .unwrap_err()
            .code,
        "operation_cancelled"
    );
    assert_eq!(lab.memory.raw(CONTROL).unwrap(), control);
}

fn close_with_changed_readback(change: &'static str) {
    let lab = Lab::new();
    let owned = lab.claim("resume", &lab.predecessor()).unwrap();
    let sealed = lab.seal_prepared(&owned);
    let memory = lab.memory.clone();
    let name = lab.ops().name(owned.operation_id(), "journal.json");
    let attempt = owned.attempt().to_owned();
    let fence = owned.fence_generation();
    let reads = Arc::new(AtomicUsize::new(0));
    let observed = reads.clone();
    lab.memory.hook(Op::Put, "journal.json", move || {
        let read_memory = memory.clone();
        memory.hook(Op::Get, "journal.json", move || {
            observed.fetch_add(1, Ordering::SeqCst);
            let mut journal: Value =
                serde_json::from_slice(&read_memory.raw(&name).unwrap()).unwrap();
            assert_eq!(journal["closed"], json!(true));
            assert_eq!(journal["attempt"], json!(attempt));
            assert_eq!(journal["fence"], json!(fence));
            assert_eq!(
                journal["suffix"]["completion_digest"],
                json!("a".repeat(64))
            );
            match change {
                "different" => journal["suffix"]["completion_digest"] = json!("b".repeat(64)),
                "missing" => {
                    journal["suffix"]
                        .as_object_mut()
                        .unwrap()
                        .remove("completion_digest");
                }
                "unreadable" => {
                    read_memory.fault(Op::Get, "journal.json", Fault::Refuse, 0, 1);
                    return;
                }
                _ => unreachable!(),
            }
            read_memory.set_raw(&name, &serde_json::to_vec(&journal).unwrap());
        });
    });
    assert!(
        lab.ops()
            .close_transfer_suffix(
                &owned,
                &ResolvedSuffixCompletion::for_test("a".repeat(64)),
                &sealed
            )
            .is_err()
    );
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[test]
fn review_close_requires_exact_digest_readback() {
    close_with_changed_readback("different");
}

#[test]
fn review_close_requires_present_digest_readback() {
    close_with_changed_readback("missing");
}

#[test]
fn review_close_requires_readable_readback() {
    close_with_changed_readback("unreadable");
}
