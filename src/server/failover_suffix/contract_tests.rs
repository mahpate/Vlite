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

/// `payload()` with its first reason's subject replaced.
fn with_subject(subject: String) -> EventPayload {
    let mut value = payload();
    let SuffixEvent::PendingClassification { pending, .. } = &mut value.event else {
        unreachable!()
    };
    pending.reasons[0].subject = subject;
    value
}

/// E1 review F2: a text is at most 2048 UTF-8 bytes, a literal bound pinned
/// on its own. 2048 bytes are accepted and 2049 refused, by the validator,
/// the encoder and the decoder alike, whatever the character count.
#[test]
fn review_f2_a_text_is_at_most_2048_utf8_bytes() {
    // 682 three-byte characters are 2046 bytes.
    let wide = "€".repeat(682);
    for (subject, accepted) in [
        ("x".repeat(2048), true),
        ("x".repeat(2049), false),
        (format!("{wide}xx"), true),
        (format!("{wide}xxx"), false),
    ] {
        let name = format!(
            "{} bytes, {} characters",
            subject.len(),
            subject.chars().count()
        );
        assert_eq!(valid_text(&subject), accepted, "{name}");
        let value = with_subject(subject);
        assert_eq!(value.encode().is_ok(), accepted, "{name}");
        let bytes = serde_json::to_vec(&value).unwrap();
        assert_eq!(EventPayload::decode(&bytes).is_ok(), accepted, "{name}");
    }
}

/// E1 review F2: a bounded vector holds at most 128 entries, a literal
/// bound pinned on its own for each vector of a pending classification and
/// for a round's dependencies. 128 short, valid entries are accepted and 129
/// refused, by the encoder and the decoder.
#[test]
fn review_f2_a_vector_holds_at_most_128_entries() {
    type Edit = fn(&mut PendingClassification, usize);
    let edits: [(&str, Edit); 5] = [
        ("evidence", |p, n| p.evidence = vec![receipt(); n]),
        ("unresolved actions", |p, n| {
            p.unresolved_actions = vec![receipt(); n]
        }),
        ("reasons", |p, n| {
            p.reasons = vec![
                PendingReason {
                    category: "Missing".into(),
                    subject: "volume-1".into(),
                };
                n
            ]
        }),
        ("rounds", |p, n| p.rounds = vec![p.rounds[0].clone(); n]),
        ("a round's dependencies", |p, n| {
            p.rounds[0].dependencies = vec![receipt(); n]
        }),
    ];
    for (name, edit) in edits {
        for (count, accepted) in [(128, true), (129, false)] {
            let mut value = payload();
            let SuffixEvent::PendingClassification { pending, .. } = &mut value.event else {
                unreachable!()
            };
            edit(pending, count);
            assert_eq!(value.encode().is_ok(), accepted, "{name}: {count}");
            let bytes = serde_json::to_vec(&value).unwrap();
            assert_eq!(
                EventPayload::decode(&bytes).is_ok(),
                accepted,
                "{name}: {count}"
            );
        }
    }
}

/// `payload()` grown, through forty reasons' subjects, to exactly `total`
/// encoded bytes.
fn sized(total: usize) -> EventPayload {
    let mut value = payload();
    let SuffixEvent::PendingClassification { pending, .. } = &mut value.event else {
        unreachable!()
    };
    pending.reasons = vec![
        PendingReason {
            category: "Missing".into(),
            subject: "x".into(),
        };
        40
    ];
    let mut remaining = total - serde_json::to_vec(&value).unwrap().len();
    let SuffixEvent::PendingClassification { pending, .. } = &mut value.event else {
        unreachable!()
    };
    for reason in &mut pending.reasons {
        let grown = remaining.min(2047);
        reason.subject.push_str(&"x".repeat(grown));
        remaining -= grown;
    }
    assert_eq!(remaining, 0);
    assert_eq!(serde_json::to_vec(&value).unwrap().len(), total);
    value
}

/// E1 review F2: an event is at most 65536 encoded bytes, a literal bound
/// pinned on its own. An event of exactly 65536 bytes encodes and decodes,
/// and one of 65537 refuses; so does a valid encoding padded with
/// whitespace to 65537 bytes, while one padded to 65536 decodes.
#[test]
fn review_f2_an_event_is_at_most_65536_bytes() {
    for (total, accepted) in [(65536, true), (65537, false)] {
        let value = sized(total);
        assert_eq!(value.encode().is_ok(), accepted, "{total}");
        let bytes = serde_json::to_vec(&value).unwrap();
        assert_eq!(EventPayload::decode(&bytes).is_ok(), accepted, "{total}");
        let mut padded = payload().encode().unwrap();
        padded.resize(total, b' ');
        assert_eq!(
            EventPayload::decode(&padded).is_ok(),
            accepted,
            "padded to {total}"
        );
    }
}
