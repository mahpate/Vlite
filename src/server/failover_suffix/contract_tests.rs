use super::*;

pub(super) fn identity() -> SuffixIdentity {
    SuffixIdentity {
        tenant: "tenant".into(),
        operation_id: "operation".into(),
        phase_two_id: "phase-two".into(),
        request_digest: "a".repeat(64),
        target_digest: "b".repeat(64),
        authority_store_id: "https://store.example/container".into(),
        authority_prefix: "authority/".into(),
        lifecycle_generation: 1,
        attempt: "resume".into(),
        fence: 2,
        reservation_id: "reservation".into(),
        reservation_generation: 1,
        transfer_receipt: "c".repeat(64),
        context_digest: "d".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

pub(super) fn receipt() -> ReceiptRef {
    ReceiptRef {
        locator: "evidence/checkpoint".into(),
        digest: "e".repeat(64),
        revision: "opaque-etag".into(),
    }
}

pub(super) fn pending() -> SuffixEvent {
    SuffixEvent::PendingClassification {
        identity: identity(),
        pending: PendingClassification {
            rounds: vec![VolumeRoundRef {
                volume: "volume-1".into(),
                round: "round-1".into(),
                roster_revision: "roster-etag".into(),
                inventory_revision: "inventory-etag".into(),
                dependencies: vec![receipt()],
            }],
            reasons: [
                "Missing",
                "Unreadable",
                "Invalid",
                "Changed",
                "Persistence",
                "Capacity",
            ]
            .into_iter()
            .map(|category| PendingReason {
                category: category.into(),
                subject: "volume-1".into(),
            })
            .collect(),
            evidence: vec![receipt()],
            unresolved_actions: vec![receipt()],
            checkpoint: receipt(),
        },
    }
}

fn payload() -> EventPayload {
    EventPayload {
        schema: EVENT_SCHEMA.into(),
        reference: EventPosition {
            sequence: 1,
            parent: None,
        },
        event: pending(),
    }
}

#[test]
fn pending_decoder_is_strict_owned_and_restartable() {
    let value = payload();
    let bytes = value.encode().unwrap();
    assert_eq!(EventPayload::decode(&bytes).unwrap(), value);
    for category in ["Unknown", "missing", "", " Missing"] {
        let mut json = serde_json::to_value(&value).unwrap();
        json["event"]["pending"]["reasons"][0]["category"] = category.into();
        assert!(EventPayload::decode(&serde_json::to_vec(&json).unwrap()).is_err());
        assert!(serde_json::from_value::<EventPayload>(json).is_err());
    }
    let mut json = serde_json::to_value(&value).unwrap();
    json["event"]["pending"]["extra"] = true.into();
    assert!(EventPayload::decode(&serde_json::to_vec(&json).unwrap()).is_err());
}

#[test]
fn invalid_and_oversize_payloads_refuse_without_truncating() {
    let mut value = payload();
    let SuffixEvent::PendingClassification { pending, .. } = &mut value.event else {
        unreachable!()
    };
    pending.reasons[0].subject = "x".repeat(MAX_EVENT_BYTES + 1);
    assert!(value.encode().is_err());
    assert!(EventPayload::decode(&vec![b' '; MAX_EVENT_BYTES + 1]).is_err());
    let mut padded = payload().encode().unwrap();
    padded.resize(MAX_EVENT_BYTES + 1, b' ');
    assert!(serde_json::from_slice::<EventPayload>(&padded).is_ok());
    assert!(EventPayload::decode(&padded).is_err());
    let mut value = payload();
    value.reference.sequence = 2;
    assert!(value.encode().is_err());
    value.reference.parent = Some("f".repeat(64));
    assert!(value.encode().is_ok());
    let SuffixEvent::PendingClassification { identity, .. } = &mut value.event else {
        unreachable!()
    };
    identity.fence = 0;
    assert!(value.encode().is_err());
}
