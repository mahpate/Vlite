//! Trusted source and decision-36 wire regressions.

use super::*;
use crate::server::{
    cloud_backup::fake::{Fault, Memory, Op},
    failover::operations::phase_two::lifecycle::suffix::qualification::{self, D9Candidate},
    failover::operations::phase_two::lifecycle::suffix::{contract, driver::IdentityContext},
    tenant_provisioning::landed_fixture::Landed,
};
use no_readers::Sources;
use serde_json::json;

#[test]
fn authentic_transfer_constructs_sources_but_missing_identity_is_pending() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), &owned)
        .expect("an authentic held Transfer must construct live sources");
    assert!(matches!(
        sources.custody(),
        Err(no_readers::Outcome::Pending { .. })
    ));
    assert!(matches!(
        sources.route_history(),
        Err(no_readers::Outcome::Unsupported { .. })
    ));
}

#[test]
fn decision36_stage_is_closed_and_drops_wire_custody() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let artifact = serde_json::to_value(&candidate.archive_target).unwrap();
    let seed = json!({"kind": "seed-preflight", "seed_intent": artifact, "seed_receipt": artifact});
    let suffix = json!({
        "kind": "suffix-live",
        "operation_id": "1".repeat(32),
        "attempt_id": "suffix",
        "fence": 3,
        "reservation": artifact,
    });
    for stage in [&seed, &suffix] {
        let parsed: C4Stage = serde_json::from_value(stage.clone()).unwrap();
        assert_eq!(&serde_json::to_value(&parsed).unwrap(), stage);
    }
    let mut other = seed.clone();
    other["kind"] = json!("production");
    let mut extra = suffix.clone();
    extra["enabled"] = json!(true);
    for refused in [other, extra] {
        assert!(serde_json::from_value::<C4Stage>(refused).is_err());
    }
}

#[test]
fn incomplete_c4_is_never_an_inventory_authority() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let lab = Landed::new();
    let evidence = Memory::default();
    assert!(matches!(
        lab.operations().verify_campaign_c4(
            &evidence,
            &candidate.binding,
            &candidate.c4.foundation,
            &candidate.c4.foundation,
            C4Expected::SeedPreflight {
                coordination: &evidence
            },
        ),
        Err(no_readers::Outcome::Pending { .. })
    ));
}

#[test]
fn raw_operation_requires_a_real_retained_type_and_name() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), &owned)
        .expect("authentic source constructor");
    let name = lab
        .operations()
        .name(&lab.intent().operation_id, "intent.json");
    let bytes = lab.memory().raw(&name).unwrap();
    let object = sources.operation_object(&name, &bytes).unwrap();
    assert_eq!(object.tenant, lab.intent().tenant_id);
    assert!(!object.create);
    assert_eq!(object.intent.digest, sha256_hex(&bytes));
    assert!(matches!(
        sources.operation_object(&name, b"{}"),
        Err(no_readers::Outcome::Pending {
            category: no_readers::Category::Changed,
            ..
        })
    ));
    let unknown = format!("{name}/unrecognized");
    lab.memory().set_raw(&unknown, &bytes);
    for rejected in [unknown, name.replacen("ops/", "foreign/", 1)] {
        assert!(matches!(
            sources.operation_object(&rejected, &bytes),
            Err(no_readers::Outcome::Refused { .. })
        ));
    }
}

fn retain_identity(lab: &Landed, owned: &SuffixOwned) -> contract::SuffixIdentity {
    let identity = owned
        .identity(
            lab.landed(),
            &IdentityContext {
                reservation_id: lab.landed().phase_two_id().into(),
                reservation_generation: 1,
                context_digest: "d".repeat(64),
                measurement_profile: "measurement-v1".into(),
            },
        )
        .unwrap();
    lab.operations()
        .append_suffix_event(
            owned,
            &contract::SuffixEvent::LandedBound {
                identity: identity.clone(),
                receipt: contract::ReceiptRef {
                    locator: "retained-transfer".into(),
                    digest: lab.landed().receipt().into(),
                    revision: "native-etag".into(),
                },
            },
        )
        .unwrap();
    identity
}

#[test]
fn custody_reloads_journal_highwater_slot_target_l_and_cancellation() {
    for mutation in 0..6 {
        let lab = Landed::new();
        let owned = lab.claim("suffix").unwrap();
        let identity = retain_identity(&lab, &owned);
        let sources = lab
            .operations()
            .no_reader_sources(lab.objects(), lab.intent(), &owned)
            .unwrap();
        let before = sources.custody().unwrap();
        assert_eq!(before.identity, identity);
        let (name, pointer, value) = match mutation {
            0 => (
                lab.operations()
                    .name(&lab.intent().operation_id, "fence.json"),
                "/fence",
                json!(owned.fence_generation() + 1),
            ),
            1 => (
                lab.operations()
                    .name(&lab.intent().operation_id, "journal.json"),
                "/attempt",
                json!("other"),
            ),
            2 => (
                "control/state.json".into(),
                "/lifecycle/0/slot/cancellation_requested",
                json!(true),
            ),
            3 => (
                "control/state.json".into(),
                "/lifecycle/0/generation",
                json!(999),
            ),
            4 => (
                lab.operations()
                    .name(&lab.intent().operation_id, "binding.json"),
                "/target/target_id",
                json!("other-target"),
            ),
            _ => (
                lab.operations()
                    .name(&lab.intent().operation_id, "intent.json"),
                "/payload/target/authority_prefix",
                json!("foreign/"),
            ),
        };
        let mut raw: serde_json::Value =
            serde_json::from_slice(&lab.memory().raw(&name).unwrap()).unwrap();
        *raw.pointer_mut(pointer).expect(pointer) = value;
        lab.memory()
            .set_raw(&name, &serde_json::to_vec(&raw).unwrap());
        assert!(
            sources.custody().is_err(),
            "cached custody admitted mutation {mutation}"
        );
    }
}

#[test]
fn route_history_rechecks_custody_after_the_accessor() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), &owned)
        .unwrap();
    let memory = lab.memory().clone();
    let mark = lab
        .operations()
        .name(&lab.intent().operation_id, "fence.json");
    lab.memory().hook(Op::Get, "control/state.json", move || {
        let mut raw: serde_json::Value =
            serde_json::from_slice(&memory.raw(&mark).unwrap()).unwrap();
        raw["fence"] = json!(999);
        memory.set_raw(&mark, &serde_json::to_vec(&raw).unwrap());
    });
    assert!(matches!(
        sources.route_history(),
        Err(no_readers::Outcome::Pending {
            category: no_readers::Category::Changed,
            ..
        })
    ));
}

#[test]
fn all_retained_suffix_records_are_classified_and_create_cannot_hide_in_ancillary() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    retain_identity(&lab, &owned);
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), &owned)
        .unwrap();
    for name in
        lab.memory().names().into_iter().filter(|name| {
            name.starts_with(&format!("ops/operations/{}/", lab.intent().operation_id))
        })
    {
        let object = sources
            .operation_object(&name, &lab.memory().raw(&name).unwrap())
            .unwrap();
        assert_eq!(object.tenant, lab.intent().tenant_id);
        assert!(!object.create);
    }
    let id = "e".repeat(32);
    let mut create = lab.intent().clone();
    create.operation_id = id.clone();
    create.payload = Payload::Create {
        name: "same-tenant".into(),
        max_vectors: None,
        writer_profile: sha256_hex(b"profile"),
        initialization: sha256_hex(b"initialization"),
        resources: vec![],
        secret_versions: vec![],
        archive_target: None,
    };
    create.request_digest = sha256_hex(&serde_json::to_vec(&create.payload).unwrap());
    create.contents = vec![sha256_hex(b"profile"), sha256_hex(b"initialization")];
    for bytes in [b"profile".as_slice(), b"initialization".as_slice()] {
        lab.memory()
            .set_raw(&lab.operations().content_name(&sha256_hex(bytes)), bytes);
    }
    let intent_name = lab.operations().name(&id, "intent.json");
    lab.memory()
        .set_raw(&intent_name, &serde_json::to_vec(&create).unwrap());
    let journal = Journal {
        schema: SCHEMA.into(),
        operation_id: id.clone(),
        generation: 0,
        attempt: None,
        fence: 0,
        steps: vec![],
        closed: false,
        suffix: None,
    };
    let name = lab.operations().name(&id, "journal.json");
    let bytes = serde_json::to_vec(&journal).unwrap();
    lab.memory().set_raw(&name, &bytes);
    let object = sources.operation_object(&name, &bytes).unwrap();
    assert!(
        object.create,
        "an ancillary object must resolve its Create intent"
    );
    assert_eq!(object.tenant, lab.intent().tenant_id);
    lab.memory().remove(&intent_name);
    assert!(sources.operation_object(&name, &bytes).is_err());
}

fn retain(store: &Memory, bytes: &[u8]) -> ArtifactRef {
    let hash = sha256_hex(bytes);
    let name = format!("objects/{hash}");
    let etag = store.put(&name, bytes, Cond::Create).unwrap();
    ArtifactRef {
        name,
        raw_sha256: hash,
        byte_length: bytes.len() as u64,
        media_type: "application/json".into(),
        retention_revision: etag,
    }
}

fn scan(store: &Memory) -> C4Scan {
    let request = retain(
        store,
        br#"{"method":"GET","path":"/subscriptions/test?api-version=1"}"#,
    );
    let response = retain(store, br#"{"value":[]}"#);
    C4Scan {
        kind: "resources".into(),
        request_sha256: request.raw_sha256.clone(),
        pages: vec![C4Page {
            ordinal: 0,
            request,
            response,
            status_code: 200,
            continuation: C4Continuation::Terminal,
        }],
        status: C4ScanStatus::Complete,
    }
}

#[test]
fn complete_scan_requires_raw_artifacts_exact_chain_status_and_terminal() {
    for mutation in 0..9 {
        let store = Memory::default();
        let mut scan = scan(&store);
        verify_scan(&store, &scan).unwrap();
        match mutation {
            0 => scan.request_sha256 = "f".repeat(64),
            1 => scan.pages[0].ordinal = 1,
            2 => scan.pages[0].status_code = 403,
            3 => {
                scan.pages[0].continuation = C4Continuation::Next {
                    request_sha256: "f".repeat(64),
                }
            }
            4 => scan.pages[0].response.byte_length += 1,
            5 => store.set_raw(&scan.pages[0].response.name, b"changed"),
            6 => scan.status = C4ScanStatus::Incomplete,
            7 => scan.pages.clear(),
            _ => scan.pages = vec![scan.pages[0].clone(); 51],
        }
        assert!(
            verify_scan(&store, &scan).is_err(),
            "scan mutation {mutation}"
        );
    }
}

#[test]
fn complete_multipage_scan_links_each_exact_next_request() {
    let store = Memory::default();
    let mut scan = scan(&store);
    let request = retain(
        &store,
        br#"{"method":"GET","path":"/subscriptions/test?api-version=1&next=2"}"#,
    );
    scan.pages[0].continuation = C4Continuation::Next {
        request_sha256: request.raw_sha256.clone(),
    };
    scan.pages.push(C4Page {
        ordinal: 1,
        request,
        response: scan.pages[0].response.clone(),
        status_code: 200,
        continuation: C4Continuation::Terminal,
    });
    verify_scan(&store, &scan).unwrap();
    scan.pages[0].continuation = C4Continuation::Terminal;
    assert!(verify_scan(&store, &scan).is_err());
}

#[test]
fn c4_stage_scan_page_and_bypass_deny_unknown_and_duplicate_keys() {
    let store = Memory::default();
    let scan = scan(&store);
    let bytes = canonical(&scan).unwrap();
    decode_canonical::<C4Scan>(&bytes).unwrap();
    let mut value = serde_json::to_value(&scan).unwrap();
    for pointer in ["", "/pages/0", "/pages/0/request", "/pages/0/continuation"] {
        let original = value.clone();
        value
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unknown".into(), json!(true));
        assert!(decode_canonical::<C4Scan>(&canonical(&value).unwrap()).is_err());
        value = original;
    }
    let duplicate = String::from_utf8(bytes).unwrap().replacen(
        "\"kind\":\"resources\"",
        "\"kind\":\"resources\",\"kind\":\"resources\"",
        1,
    );
    assert!(decode_canonical::<C4Scan>(duplicate.as_bytes()).is_err());
    let bypass = C4Bypass {
        digest: tagged("vlite.s8-c4-bypass/1", &json!([])).unwrap(),
        nonempty: false,
    };
    let mut value = serde_json::to_value(bypass).unwrap();
    value["rows"] = json!([]);
    assert!(serde_json::from_value::<C4Bypass>(value).is_err());
}

#[test]
fn stage_fence_is_positive_safe_and_no_wire_custody_is_accepted() {
    let store = Memory::default();
    let artifact = retain(&store, b"reservation");
    let stage = json!({ "kind":"suffix-live", "operation_id":"a".repeat(32),
        "attempt_id":"suffix", "fence":1, "reservation":artifact });
    for fence in [json!(0), json!(SAFE_UINT_MAX + 1), json!(-1), json!(1.5)] {
        let mut wrong = stage.clone();
        wrong["fence"] = fence;
        assert!(serde_json::from_value::<C4Stage>(wrong).is_err());
    }
    for field in ["custody_before", "custody_after", "route_history"] {
        let mut wrong = stage.clone();
        wrong[field] = json!(artifact);
        assert!(serde_json::from_value::<C4Stage>(wrong).is_err());
    }
}

#[test]
fn c4_canonical_bytes_reject_whitespace_unsafe_numbers_and_non_ascii() {
    let store = Memory::default();
    let scan = scan(&store);
    let mut bytes = canonical(&scan).unwrap();
    bytes.push(b'\n');
    assert!(decode_canonical::<C4Scan>(&bytes).is_err());
    assert!(canonical(&json!({"n": SAFE_UINT_MAX + 1})).is_err());
    assert!(canonical(&json!({"n": 1.0})).is_err());
    assert!(canonical(&json!({"s": "\u{e9}"})).is_err());
    assert_eq!(
        canonical(&json!({"z":1,"a":2})).unwrap(),
        br#"{"a":2,"z":1}"#
    );
}

#[test]
fn live_ledger_must_preserve_exact_complete_foundation_records() {
    let foundation = b"{\"event\":1}\n";
    let live = b"{\"event\":1}\n{\"event\":2}\n";
    verify_ledger_prefix(foundation, 1, live, 2).unwrap();
    for (first, count, current, records) in [
        (foundation.as_slice(), 1, b"".as_slice(), 0),
        (foundation.as_slice(), 1, b"{\"event\":1}".as_slice(), 1),
        (foundation.as_slice(), 1, b"{ \"event\":1}\n".as_slice(), 1),
        (foundation.as_slice(), 2, live.as_slice(), 2),
        (
            foundation.as_slice(),
            1,
            b"{\"event\":1}\nnot-json\n".as_slice(),
            2,
        ),
    ] {
        assert!(verify_ledger_prefix(first, count, current, records).is_err());
    }
}

#[test]
fn changed_errors_remain_changed_at_the_b_to_k_seam() {
    assert!(matches!(
        closure_outcome(changed("owner")),
        ClosureError::Changed(_)
    ));
    assert!(matches!(
        closure_outcome(unreadable("store")),
        ClosureError::Unavailable(_)
    ));
    assert!(matches!(
        closure_outcome(unsupported("history")),
        ClosureError::Unavailable(_)
    ));
    assert!(matches!(
        closure_outcome(invalid_history("foreign")),
        ClosureError::Invalid(_)
    ));
    assert!(matches!(
        seed_outcome(b1::AuthorizationError::Pending(b1::Pending::Changed)),
        ClosureError::Changed(_)
    ));
    assert!(matches!(
        seed_outcome(b1::AuthorizationError::Pending(b1::Pending::Unreadable)),
        ClosureError::Unavailable(_)
    ));
    assert!(matches!(
        seed_outcome(b1::AuthorizationError::Unsupported(
            b1::Support::TenantProvenance
        )),
        ClosureError::Unavailable(_)
    ));
    assert!(matches!(
        seed_outcome(b1::AuthorizationError::Refused(b1::Code::Approval)),
        ClosureError::Invalid(_)
    ));
}

#[test]
fn c4_invocation_journal_is_create_only_and_never_adopts_reuse() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let memory = Arc::new(Memory::default());
    let ops = Operations::new(memory.clone(), "actual-operation-root");
    let live = retain(memory.as_ref(), b"live packet");
    let invocation = "a".repeat(32);
    ops.consume_c4_invocation(&candidate.binding, &invocation, &live)
        .unwrap();
    let journal: Vec<_> = memory
        .names()
        .into_iter()
        .filter(|name| name.starts_with("actual-operation-root/c4-invocations/"))
        .collect();
    assert_eq!(journal.len(), 1);
    assert!(matches!(
        ops.consume_c4_invocation(&candidate.binding, &invocation, &live),
        Err(no_readers::Outcome::Pending {
            category: no_readers::Category::Changed,
            ..
        })
    ));
    let restarted = Operations::new(memory, "actual-operation-root");
    assert!(
        restarted
            .consume_c4_invocation(&candidate.binding, &invocation, &live)
            .is_err()
    );
}

#[test]
fn ambiguous_invocation_journal_never_authorizes_a_call() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    for fault in [Fault::Before, Fault::After] {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), "ops");
        let live = retain(memory.as_ref(), b"live packet");
        let invocation = "a".repeat(32);
        memory.fault(Op::Put, "/c4-invocations/", fault, 0, 1);
        assert!(
            ops.consume_c4_invocation(&candidate.binding, &invocation, &live)
                .is_err()
        );
        if fault == Fault::After {
            assert!(
                ops.consume_c4_invocation(&candidate.binding, &invocation, &live)
                    .is_err()
            );
        }
    }
}
