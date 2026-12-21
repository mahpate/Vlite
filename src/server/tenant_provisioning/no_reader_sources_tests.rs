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

const VECTOR_BINDING: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/binding.json"
);
const VECTOR_FOUNDATION: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/foundation.json"
);
const VECTOR_LIVE: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/live.json"
);
const VECTOR_BYPASS: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/bypass.json"
);
const VECTOR_OBJECTS: &[u8] = include_bytes!(
    "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s8-c4-vectors/objects.json"
);

#[test]
fn c4_v1_vectors_pin_every_published_digest() {
    let table = [
        (
            VECTOR_BINDING,
            "9686f6dd6f7028c7ef99fdc74d2f199c2963182b89872f0ca2c0cf336ab1d22a",
            "vlite.s8-c4-binding/1",
            "f05979adb4e1d1064ccddfb51f88c106469587ac732da775b089f8447f0a1626",
        ),
        (
            VECTOR_FOUNDATION,
            "43cd854315bad1edc328640debbf32f297a9647880b566615af7b8d2097fb833",
            C4_FOUNDATION_SCHEMA,
            "fa8e0d3441a490a9f831195ed3a44c4114f6bbc87f00809438e6dae57f743784",
        ),
        (
            VECTOR_LIVE,
            "8d39dba2665a8f1ab4846678ff0536b3ccc43d9b5a4c6f2d344a7475bc785169",
            C4_LIVE_SCHEMA,
            "df48a1d31608897b189086d0f4436441a67744c03646c156438f1050cc3ba8a9",
        ),
        (
            VECTOR_BYPASS,
            "8a8db9bd87bfa076bc345b266879649bd3b6ca52eed9bf2d7b9b180531349065",
            "vlite.s8-c4-bypass/1",
            "887c275dc98467884c5cff0a098b05de7f0fa1e78f3bfb502877fae59b937d19",
        ),
    ];
    for (bytes, raw, domain, digest) in table {
        assert_eq!(sha256_hex(bytes), raw);
        let value: serde_json::Value = decode_canonical(bytes).unwrap();
        assert_eq!(tagged(domain, &value).unwrap().value, digest);
    }
    assert_eq!(
        sha256_hex(VECTOR_OBJECTS),
        "327b826f32271f772c3c82c5aee9173182771470d45f648719b2f144adf98361"
    );
}

#[test]
fn c4_v1_binding_profile_rejects_noncanonical_scope_and_principal_values() {
    let binding: CampaignBinding = decode_canonical(VECTOR_BINDING).unwrap();
    verify_binding(&binding).unwrap();
    for mutation in 0..6 {
        let mut other = binding.clone();
        match mutation {
            0 => other.platform.filesystem = "ext4X".into(),
            1 => other.archive.endpoint = "https://another.blob.core.windows.net".into(),
            2 => other.principals.run.directory_id = "00000000-0000-0000-0000-000000000000".into(),
            3 => {
                other.principals.w0.resource_id =
                    other.principals.w0.resource_id.to_ascii_uppercase()
            }
            4 => other.archive.container = "invalid--container".into(),
            _ => {
                other.scope.tenant_id = other.scope.tenant_id.to_ascii_uppercase().replace('1', "A")
            }
        }
        assert!(matches!(
            verify_binding(&other),
            Err(no_readers::Outcome::Refused { .. })
        ));
    }
}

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
    let history = sources
        .route_history()
        .expect("R's authenticated history resolves for an authentic held Transfer");
    // Landed's TENANT, reserved unrouted: no route then, and none published since.
    assert_eq!(history.tenant, "0123456789abcdef0123456789abcdef");
    assert_eq!(history.expected_route_at_reservation, None);
    assert_eq!(history.record_at_reservation, None);
    assert_eq!(history.current, None);
    assert!(history.links.is_empty());
    assert!(
        history
            .reservation
            .name
            .starts_with("control/state.json.transfer-history/")
    );
}

#[test]
fn paired_inventory_domain_uses_exact_store_identity_roots_and_transfer() {
    let lab = Landed::new();
    let Payload::Transfer { target, .. } = &lab.intent().payload else {
        unreachable!()
    };
    let (endpoint, container) = target.authority_store_id.rsplit_once('/').unwrap();
    let mut binding: CampaignBinding =
        serde_json::from_value(qualification::tests::candidate()["binding"].clone()).unwrap();
    binding.scope.tenant_id = lab.intent().tenant_id.clone();
    binding.scope.installation_id = target.installation_id.clone();
    binding.scope.scope_id = target.scope_id.clone();
    binding.scope.lineage = target.lineage.clone();
    binding.scope.authority = qualification::TrustedStoreScope {
        endpoint: endpoint.into(),
        account: "target".into(),
        container: container.into(),
        prefix: target.authority_prefix.clone(),
        ..binding.scope.authority
    };
    binding.scope.operations = qualification::TrustedStoreScope {
        container: "control".into(),
        prefix: "ops/".into(),
        ..binding.scope.authority.clone()
    };
    binding.archive = qualification::TrustedStoreScope {
        container: "data".into(),
        ..binding.scope.authority.clone()
    };
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let make = |binding: CampaignBinding| {
        let authority = Arc::new(Memory::default());
        let archive = Arc::new(Memory::default());
        let evidence = Arc::new(Memory::default());
        TrustedInvocation::for_test(
            lab.operations(),
            VECTOR_NOW,
            binding.clone(),
            b"target".to_vec(),
            crate::server::cloud_backup::Sets::new(
                authority.clone(),
                archive.clone(),
                false,
                binding.scope.authority.prefix.clone(),
            ),
            StorePair::for_test(authority, binding.scope.authority.clone()),
            StorePair::for_test(lab.memory().clone(), binding.scope.operations.clone()),
            StorePair::for_test(archive, binding.archive.clone()),
            StorePair::for_test(
                evidence,
                qualification::TrustedStoreScope {
                    container: "evidence".into(),
                    ..binding.archive.clone()
                },
            ),
            super::super::trusted_invocation::C4Refs::for_test(
                candidate.c4.foundation.clone(),
                candidate.c4.foundation.clone(),
            ),
        )
        .unwrap()
    };
    let invocation = make(binding.clone());
    let domain = lab
        .operations()
        .no_reader_domain(&invocation, lab.intent())
        .unwrap();
    assert_eq!(domain.authority.store_id, target.authority_store_id);
    assert_eq!(domain.authority.prefix, target.authority_prefix);
    assert_eq!(domain.operation_root.prefix, "ops");
    assert!(std::ptr::eq(
        domain.operations,
        invocation.operations().store().as_ref()
    ));
    binding.scope.scope_id = "another-scope".into();
    let foreign = make(binding);
    assert!(matches!(
        lab.operations().no_reader_domain(&foreign, lab.intent()),
        Err(no_readers::Outcome::Refused { .. })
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
    let world = VectorWorld::new();
    let invocation = world.invocation(&world.foundation_ref, &world.live_ref, VECTOR_NOW);
    world
        .evidence
        .memory
        .remove(&format!("retained/{}", world.live_ref.name));
    assert!(matches!(
        world.verify(&invocation),
        Err(no_readers::Outcome::Pending { .. })
    ));
    for incomplete in [false, true] {
        let world = VectorWorld::new();
        let (foundation, mut live) = world.preflight();
        if incomplete {
            let mut packet: Live = decode_canonical(
                &Evidence {
                    pair: &world.evidence_pair,
                }
                .read(&live, MAX_BYTES)
                .unwrap(),
            )
            .unwrap();
            packet.scans[0].status = C4ScanStatus::Incomplete;
            live = world.publish(&canonical(&packet).unwrap());
        } else {
            world
                .evidence
                .memory
                .fault(Op::Get, &live.name, Fault::Before, 0, 1);
        }
        let invocation = world.invocation(&foundation, &live, VECTOR_NOW);
        assert!(matches!(
            world.verify(&invocation),
            Err(no_readers::Outcome::Pending { .. })
        ));
    }
}

#[test]
fn evidence_read_requires_exact_returned_version_hash_length_and_bounded_name() {
    let world = VectorWorld::new();
    let evidence = Evidence {
        pair: &world.evidence_pair,
    };
    let reference = world.publish(b"retained bytes");
    assert_eq!(evidence.read(&reference, 64).unwrap(), b"retained bytes");
    for mutation in 0..6 {
        let world = VectorWorld::new();
        let evidence = Evidence {
            pair: &world.evidence_pair,
        };
        let reference = world.publish(b"retained bytes");
        let mut other = reference.clone();
        let mut max = 64;
        match mutation {
            0 => other.retention_revision = "\"changed\"".into(),
            1 => {
                world
                    .evidence
                    .memory
                    .set_raw(&format!("retained/{}", other.name), b"rewritten data");
                other.retention_revision = world
                    .evidence
                    .get(&format!("retained/{}", other.name), max)
                    .unwrap()
                    .etag;
            }
            2 => other.byte_length += 1,
            3 => max = 1,
            4 => other.name = format!("../{}", other.name),
            _ => {
                other.byte_length = 1;
                max = 1;
            }
        }
        assert!(
            matches!(
                evidence.read(&other, max),
                Err(no_readers::Outcome::Pending {
                    category: no_readers::Category::Changed,
                    ..
                })
            ),
            "evidence mutation {mutation} must be Pending(Changed)"
        );
    }
}

#[test]
fn oversize_product_refuses_capacity_but_oversize_evidence_is_changed() {
    let world = VectorWorld::new();
    let evidence = Evidence {
        pair: &world.evidence_pair,
    };
    let reference = world.publish(b"{}");
    let product = Memory::default();
    product.set_raw("stage.json", &vec![b' '; MAX_BYTES as usize + 1]);
    assert!(matches!(
        compare_product(&product, "stage.json", &evidence, &reference),
        Err(no_readers::Outcome::Refused {
            code: no_readers::Code::Capacity,
            ..
        })
    ));
    let mut tight = reference.clone();
    tight.byte_length = 1;
    assert!(matches!(
        evidence.read(&tight, 1),
        Err(no_readers::Outcome::Pending {
            category: no_readers::Category::Changed,
            ..
        })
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
        bootstrap_excluded: false,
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
    let terminal_response = scan.pages[0].response.clone();
    let request = retain(
        &store,
        br#"{"method":"GET","path":"/subscriptions/test?api-version=1&$skiptoken=2"}"#,
    );
    scan.pages[0].continuation = C4Continuation::Next {
        request_sha256: request.raw_sha256.clone(),
    };
    scan.pages[0].response = retain(&store, br#"{"nextLink":"https://management.azure.com/subscriptions/test?api-version=1&$skiptoken=2","value":[]}"#);
    scan.pages.push(C4Page {
        ordinal: 1,
        request,
        response: terminal_response,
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
fn published_ledger_rejects_non_jsonl_wrong_counts_and_rewritten_prefix() {
    let world = VectorWorld::new();
    let foundation: Foundation = decode_canonical(VECTOR_FOUNDATION).unwrap();
    let original: Live = decode_canonical(VECTOR_LIVE).unwrap();
    let store = Evidence {
        pair: &world.evidence_pair,
    };
    for mutation in 0..3 {
        let mut live = original.clone();
        match mutation {
            0 => {
                live.ledger = world.publish(b"not-json\n");
                live.ledger.media_type = "application/x-ndjson".into();
                live.ledger_records = 1;
            }
            1 => live.ledger_records += 1,
            _ => {
                let bytes = store.read(&live.ledger, MAX_BYTES).unwrap();
                let rewritten = [b" ".as_slice(), bytes.as_slice()].concat();
                live.ledger = world.publish(&rewritten);
                live.ledger.media_type = "application/x-ndjson".into();
            }
        }
        assert!(
            matches!(
                verify_packets(
                    &store,
                    &world.binding,
                    &world.foundation_ref,
                    &foundation,
                    &live,
                    VECTOR_NOW,
                ),
                Err(no_readers::Outcome::Pending { .. })
            ),
            "published ledger mutation {mutation} must remain Pending"
        );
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
fn c4_invocation_journal_adopts_only_the_identical_stage() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    let memory = Arc::new(Memory::default());
    let ops = Operations::new(memory.clone(), "actual-operation-root");
    let stage = journal_stage(memory.as_ref());
    let live = retain(memory.as_ref(), b"live");
    let invocation = "a".repeat(32);
    ops.consume_c4_invocation(&candidate.binding, &invocation, &stage, &live)
        .unwrap();
    let journal: Vec<_> = memory
        .names()
        .into_iter()
        .filter(|name| name.starts_with("actual-operation-root/c4-invocations/"))
        .collect();
    assert_eq!(journal.len(), 1);
    ops.consume_c4_invocation(&candidate.binding, &invocation, &stage, &live)
        .unwrap();
    let record: serde_json::Value =
        serde_json::from_slice(&memory.raw(&journal[0]).unwrap()).unwrap();
    assert_eq!(record["stage"], serde_json::to_value(&stage).unwrap());
    assert_eq!(record["live"], serde_json::to_value(&live).unwrap());
    assert_eq!(
        record["binding_digest"],
        serde_json::to_value(tagged("vlite.s8-c4-binding/1", &candidate.binding).unwrap()).unwrap()
    );
    let restarted = Operations::new(memory.clone(), "actual-operation-root");
    restarted
        .consume_c4_invocation(&candidate.binding, &invocation, &stage, &live)
        .unwrap();
    let mut other = stage.clone();
    let C4Stage::SuffixLive(ref mut suffix) = other else {
        unreachable!()
    };
    suffix.fence += 1;
    assert!(matches!(
        restarted.consume_c4_invocation(&candidate.binding, &invocation, &other, &live),
        Err(no_readers::Outcome::Refused { .. })
    ));
    let mut binding = candidate.binding.clone();
    binding.run_id = "f".repeat(12);
    assert!(matches!(
        restarted.consume_c4_invocation(&binding, &invocation, &stage, &live),
        Err(no_readers::Outcome::Refused { .. })
    ));
    let other_live = retain(memory.as_ref(), b"another live packet");
    assert!(matches!(
        restarted.consume_c4_invocation(&candidate.binding, &invocation, &stage, &other_live),
        Err(no_readers::Outcome::Refused { .. })
    ));
    memory.set_raw(&journal[0], b"corrupt");
    assert!(matches!(
        restarted.consume_c4_invocation(&candidate.binding, &invocation, &stage, &live),
        Err(no_readers::Outcome::Refused { .. })
    ));
}

fn journal_stage(memory: &Memory) -> C4Stage {
    C4Stage::SuffixLive(Box::new(SuffixLiveStage {
        operation_id: "operation".into(),
        attempt_id: "attempt".into(),
        fence: 1,
        reservation: retain(memory, b"reservation"),
    }))
}

#[test]
fn ambiguous_invocation_journal_never_authorizes_a_call() {
    let candidate: D9Candidate = serde_json::from_value(qualification::tests::candidate()).unwrap();
    for fault in [Fault::Before, Fault::After] {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), "ops");
        let stage = journal_stage(memory.as_ref());
        let live = retain(memory.as_ref(), b"live");
        let invocation = "a".repeat(32);
        memory.fault(Op::Put, "/c4-invocations/", fault, 0, 1);
        assert!(
            ops.consume_c4_invocation(&candidate.binding, &invocation, &stage, &live)
                .is_err()
        );
        if fault == Fault::After {
            ops.consume_c4_invocation(&candidate.binding, &invocation, &stage, &live)
                .unwrap();
        }
    }
}

const VECTOR_NOW: u64 = 1_796_083_500_000;

struct VectorStore {
    memory: Memory,
    revisions: std::collections::BTreeMap<String, String>,
}

impl ObjectStore for VectorStore {
    fn get(&self, name: &str, max: u64) -> Result<crate::server::cloud_backup::Blob, StoreError> {
        let mut blob = self.memory.get(name, max)?;
        if let Some(revision) = self.revisions.get(name) {
            blob.etag = revision.clone();
        }
        Ok(blob)
    }
    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        self.memory.download(name, out, max)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.memory.put(name, bytes, cond)
    }
    fn put_file(
        &self,
        name: &str,
        path: &std::path::Path,
        cond: Cond<'_>,
    ) -> Result<String, StoreError> {
        self.memory.put_file(name, path, cond)
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.memory.delete(name)
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.memory.list(prefix)
    }
}

struct VectorWorld {
    evidence: Arc<VectorStore>,
    evidence_pair: StorePair,
    authority: Arc<Memory>,
    operations: Operations,
    binding: CampaignBinding,
    foundation_ref: ArtifactRef,
    live_ref: ArtifactRef,
}

impl VectorWorld {
    fn new() -> Self {
        use base64::Engine;
        #[derive(Deserialize)]
        struct Object {
            bytes_base64: String,
            name: String,
            retention_revision: String,
        }
        let objects: Vec<Object> = serde_json::from_slice(VECTOR_OBJECTS).unwrap();
        let memory = Memory::default();
        let mut revisions = std::collections::BTreeMap::new();
        for object in objects {
            let name = format!("retained/{}", object.name);
            memory.set_raw(
                &name,
                &base64::engine::general_purpose::STANDARD
                    .decode(object.bytes_base64)
                    .unwrap(),
            );
            revisions.insert(name, object.retention_revision);
        }
        let evidence = Arc::new(VectorStore { memory, revisions });
        let binding: CampaignBinding = decode_canonical(VECTOR_BINDING).unwrap();
        let live: Live = decode_canonical(VECTOR_LIVE).unwrap();
        let foundation_ref = live.foundation.clone();
        let evidence_pair = StorePair::for_test(evidence.clone(),
                    crate::server::failover::operations::phase_two::lifecycle::suffix::qualification::TrustedStoreScope {
                        container: "s8-evidence".into(), prefix: "retained/".into(), ..binding.archive.clone()
                    });
        let operations = Operations::new(
            Arc::new(Memory::default()),
            binding.scope.operations.prefix.trim_end_matches('/'),
        );
        let mut world = Self {
            evidence,
            evidence_pair,
            authority: Arc::new(Memory::default()),
            operations,
            binding,
            foundation_ref: foundation_ref.clone(),
            live_ref: foundation_ref,
        };
        world.live_ref = world.publish(VECTOR_LIVE);
        world
    }

    fn publish(&self, bytes: &[u8]) -> ArtifactRef {
        let hash = sha256_hex(bytes);
        let name = format!("objects/{hash}");
        let full = format!("retained/{name}");
        let revision = match self.evidence.get(&full, 16 * 1024 * 1024) {
            Ok(blob) => {
                assert_eq!(blob.bytes, bytes);
                blob.etag
            }
            Err(StoreError::NotFound) => self.evidence.put(&full, bytes, Cond::Create).unwrap(),
            Err(error) => panic!("publish: {error:?}"),
        };
        ArtifactRef {
            name,
            raw_sha256: hash,
            byte_length: bytes.len() as u64,
            media_type: "application/json".into(),
            retention_revision: revision,
        }
    }

    fn invocation(
        &self,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        now: u64,
    ) -> TrustedInvocation {
        let archive: Arc<dyn ObjectStore> = Arc::new(Memory::default());
        TrustedInvocation::for_test(
            &self.operations,
            now,
            self.binding.clone(),
            b"target".to_vec(),
            crate::server::cloud_backup::Sets::new(
                self.authority.clone(),
                archive.clone(),
                false,
                self.binding.scope.authority.prefix.clone(),
            ),
            StorePair::for_test(self.authority.clone(), self.binding.scope.authority.clone()),
            StorePair::for_test(
                self.operations.store.clone(),
                self.binding.scope.operations.clone(),
            ),
            StorePair::for_test(archive, self.binding.archive.clone()),
            self.evidence_pair.clone(),
            super::super::trusted_invocation::C4Refs::for_test(foundation.clone(), live.clone()),
        )
        .unwrap()
    }

    fn verify(&self, invocation: &TrustedInvocation) -> no_readers::Result<VerifiedCampaignC4> {
        self.operations.verify_campaign_c4(
            invocation.evidence().store().as_ref(),
            invocation.binding(),
            invocation.c4().foundation(),
            invocation.c4().live(),
            C4Expected::SeedPreflight { invocation },
        )
    }

    fn preflight(&self) -> (ArtifactRef, ArtifactRef) {
        let live: Live = decode_canonical(VECTOR_LIVE).unwrap();
        let C4Stage::SuffixLive(suffix) = live.stage else {
            unreachable!()
        };
        let seed = suffix.reservation;
        let bytes = Evidence {
            pair: &self.evidence_pair,
        }
        .read(&seed, MAX_BYTES)
        .unwrap();
        for leaf in ["seed-intent.json", "seed-receipt.json"] {
            self.authority.set_raw(
                &format!(
                    "{}seed-origins/v1/{}/{leaf}",
                    self.binding.scope.authority.prefix, self.binding.scope.tenant_id
                ),
                &bytes,
            );
        }
        let mut live: Live = decode_canonical(VECTOR_LIVE).unwrap();
        live.stage = C4Stage::SeedPreflight {
            seed_intent: seed.clone(),
            seed_receipt: seed,
        };
        (
            self.foundation_ref.clone(),
            self.publish(&canonical(&live).unwrap()),
        )
    }
}

#[test]
fn c4_v1_vectors_verify_all_retained_packets_and_seed_preflight_end_to_end() {
    let world = VectorWorld::new();
    assert_eq!(
        time_seconds("2026-12-01T00:05:00Z").unwrap() * 1000,
        VECTOR_NOW
    );
    let foundation: Foundation = decode_canonical(VECTOR_FOUNDATION).unwrap();
    let live: Live = decode_canonical(VECTOR_LIVE).unwrap();
    verify_packets(
        &Evidence {
            pair: &world.evidence_pair,
        },
        &world.binding,
        &world.foundation_ref,
        &foundation,
        &live,
        VECTOR_NOW,
    )
    .expect("published fixed vector bytes must be accepted without ledger repair");
    let store = Evidence {
        pair: &world.evidence_pair,
    };
    assert_eq!(
        store.read(&foundation.ledger, MAX_BYTES).unwrap().len(),
        9685
    );
    assert_eq!(store.read(&live.ledger, MAX_BYTES).unwrap().len(), 10127);
    assert_eq!(foundation.ledger_records, 13);
    assert_eq!(live.ledger_records, 15);
    let (foundation_ref, preflight) = world.preflight();
    let invocation = world.invocation(&foundation_ref, &preflight, VECTOR_NOW);
    let proof = world
        .verify(&invocation)
        .expect("retained vector preflight should verify");
    let packet: Live = decode_canonical(
        &Evidence {
            pair: &world.evidence_pair,
        }
        .read(&preflight, MAX_BYTES)
        .unwrap(),
    )
    .unwrap();
    assert!(
        world
            .operations
            .store
            .get(
                &format!(
                    "{}/c4-invocations/{}.json",
                    world.operations.prefix, packet.invocation_id
                ),
                MAX_BYTES,
            )
            .is_ok(),
        "verified invocation must be journaled"
    );
    assert_eq!(
        proof.foundation_digest(),
        &tagged(
            C4_FOUNDATION_SCHEMA,
            &decode_canonical::<Foundation>(
                &Evidence {
                    pair: &world.evidence_pair
                }
                .read(&foundation_ref, MAX_BYTES)
                .unwrap()
            )
            .unwrap()
        )
        .unwrap()
    );
    world
        .verify(&invocation)
        .expect("same invocation and stage adopts exact readback");
    let stale = world.invocation(&foundation_ref, &preflight, VECTOR_NOW + 301_000);
    assert!(
        matches!(
            world.verify(&stale),
            Err(no_readers::Outcome::Pending { .. })
        ),
        "freshness must be checked even after invocation adoption"
    );
}

#[test]
fn c4_v1_matrix_pages_bindings_and_artifacts_fail_closed() {
    let world = VectorWorld::new();
    let (foundation_ref, live_ref) = world.preflight();
    let store = Evidence {
        pair: &world.evidence_pair,
    };
    let first: Foundation =
        decode_canonical(&store.read(&foundation_ref, MAX_BYTES).unwrap()).unwrap();
    let current: Live = decode_canonical(&store.read(&live_ref, MAX_BYTES).unwrap()).unwrap();
    verify_packets(
        &store,
        &world.binding,
        &foundation_ref,
        &first,
        &current,
        VECTOR_NOW,
    )
    .unwrap();
    for mutation in 0..29 {
        let mut foundation = first.clone();
        let mut live = current.clone();
        match mutation {
                    0 => live.scans[0].kind = live.scans[0].kind.to_ascii_uppercase(),
                    1 => live.scans.push(live.scans[0].clone()),
                    2 => live.scans.retain(|scan| !scan.kind.ends_with(&world.binding.principals.run.object_id)),
                    3 => live.scans[0].kind = "unknown:/subscriptions/other".into(),
                    4 => live.scans[0].kind = "revisions:/subscriptions/other/resourcegroups/other/providers/microsoft.app/containerapps/app".into(),
                    5 => live.scans[0].status = C4ScanStatus::Incomplete,
                    6 => live.scans[0].pages[0].status_code = 403,
                    7 => live.scans[0].pages[0].ordinal = 2,
                    8 => live.scans[0].request_sha256 = "f".repeat(64),
                    9 => live.scans[0].pages[0].continuation = C4Continuation::Next { request_sha256: "f".repeat(64) },
                    10 => live.scans[0].pages[0].response.byte_length += 1,
                    11 => live.scans[0].pages[0].response.retention_revision = "\"foreign\"".into(),
                    12 => live.binding_digest.value = "f".repeat(64),
                    13 => foundation.binding.scope.tenant_id = "f".repeat(32),
                    14 => live.foundation_digest.domain = "sha256".into(),
                    15 => foundation.evidence_container_id = container_id(&world.binding, "otheraccount", "s8-evidence"),
                    16 => foundation.evidence_container_id = container_id(&world.binding, &world.binding.archive.account, &world.binding.archive.container),
                    17 => live.observed_to = "2026-12-01T00:05:31Z".into(),
                    18 => live.observed_from = "2026-11-30T23:59:59Z".into(),
                    19 => live.ledger_records += 1,
                    20 => live.bypass.digest.domain = "raw-sha256".into(),
                    21 => {
                        let scan = live.scans.iter_mut().find(|scan| scan.kind.starts_with("identity:")).unwrap();
                        scan.kind = scan.kind.replace("identity:/subscriptions/", "identity:/SUBSCRIPTIONS/");
                        live.scans.sort_by(|left, right| left.kind.cmp(&right.kind));
                    }
                    22 => live.scans.iter_mut().find(|scan| scan.kind.starts_with("role-definition:")).unwrap().status = C4ScanStatus::Incomplete,
                    23 => live.scans[0].pages[0].response.name = "foreign/object".into(),
                    24 => live.bypass.nonempty = false,
                    25 => {
                        let scan = live.scans.iter().find(|scan| scan.kind.starts_with("identity:")).unwrap().clone();
                        live.scans.push(scan);
                        live.scans.sort_by(|left, right| left.kind.cmp(&right.kind));
                    }
                    26 => foundation.binding.resource_group_id.push_str("-foreign"),
                    27 => {
                        live.scans.push(C4Scan {
                            kind: format!("unknown:{}/providers/microsoft.app/jobs/job", world.binding.resource_group_id),
                            ..live.scans[0].clone()
                        });
                        live.scans.sort_by(|left, right| left.kind.cmp(&right.kind));
                    }
                    _ => {
                        live.scans.push(C4Scan {
                            kind: "revisions:/subscriptions/other/resourcegroups/other/providers/microsoft.app/containerapps/app".into(),
                            ..live.scans[0].clone()
                        });
                        live.scans.sort_by(|left, right| left.kind.cmp(&right.kind));
                    }
                }
        if [13, 15, 16, 26].contains(&mutation) {
            live.foundation_digest = tagged(C4_FOUNDATION_SCHEMA, &foundation).unwrap();
        }
        assert!(
            verify_packets(
                &store,
                &world.binding,
                &foundation_ref,
                &foundation,
                &live,
                VECTOR_NOW
            )
            .is_err(),
            "accepted mutation {mutation}"
        );
    }
}

#[test]
fn c4_v1_suffix_grant_comes_from_live_custody_not_packet_fields() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    retain_identity(&lab, &owned);
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), &owned)
        .unwrap();
    let stage = SuffixLiveStage {
        operation_id: owned.operation_id().into(),
        attempt_id: owned.attempt().into(),
        fence: owned.fence_generation(),
        reservation: retain(&Memory::default(), b"reservation"),
    };
    sources.verify_stage_grant(&stage).unwrap();
    for mutation in 0..3 {
        let mut other = stage.clone();
        match mutation {
            0 => other.operation_id = "another-operation".into(),
            1 => other.attempt_id = "another-attempt".into(),
            _ => other.fence += 1,
        }
        assert!(matches!(
            sources.verify_stage_grant(&other),
            Err(no_readers::Outcome::Refused { .. })
        ));
    }
}

#[test]
fn c4_v1_evidence_scope_checks_account_and_container_independently_of_the_packet() {
    let world = VectorWorld::new();
    let (foundation_ref, live_ref) = world.preflight();
    let store = Evidence {
        pair: &world.evidence_pair,
    };
    let foundation: Foundation =
        decode_canonical(&store.read(&foundation_ref, MAX_BYTES).unwrap()).unwrap();
    let live: Live = decode_canonical(&store.read(&live_ref, MAX_BYTES).unwrap()).unwrap();
    for mutation in 0..2 {
        let mut scope = world.evidence_pair.scope().clone();
        if mutation == 0 {
            scope.account = "anotheraccount".into();
        } else {
            scope.container = world.binding.archive.container.clone();
        }
        let mut foundation = foundation.clone();
        foundation.evidence_container_id =
            container_id(&world.binding, &scope.account, &scope.container);
        let mut live = live.clone();
        live.foundation_digest = tagged(C4_FOUNDATION_SCHEMA, &foundation).unwrap();
        let pair = StorePair::for_test(world.evidence.clone(), scope);
        assert!(matches!(
            verify_packets(
                &Evidence { pair: &pair },
                &world.binding,
                &foundation_ref,
                &foundation,
                &live,
                VECTOR_NOW
            ),
            Err(no_readers::Outcome::Refused { .. })
        ));
    }
}
#[test]
fn c4_v1_stage_bytes_are_product_bytes_not_product_etags() {
    let world = VectorWorld::new();
    let (foundation_ref, preflight) = world.preflight();
    let invocation = world.invocation(&foundation_ref, &preflight, VECTOR_NOW);
    world.verify(&invocation).unwrap();
    let name = format!(
        "{}seed-origins/v1/{}/seed-intent.json",
        world.binding.scope.authority.prefix, world.binding.scope.tenant_id
    );
    let old = world.authority.get(&name, MAX_BYTES).unwrap();
    world.authority.set_raw(&name, &old.bytes);
    world
        .verify(&invocation)
        .expect("product ETag is not retention_revision");
    world.authority.set_raw(&name, b"changed");
    assert!(matches!(
        world.verify(&invocation),
        Err(no_readers::Outcome::Refused { .. })
    ));
}

#[test]
fn c4_v1_closed_findings_report_codes_and_enforce_order_and_disposition() {
    let refused = Finding {
        code: "c4_binding_mismatch".into(),
        disposition: "refuse".into(),
        subject: "/identity".into(),
    };
    assert!(
        matches!(verify_findings("REFUSED", std::slice::from_ref(&refused)),
                Err(no_readers::Outcome::Refused { reason, .. }) if reason.contains("c4_reader_capable_credential") && reason.contains("c4_binding_mismatch"))
    );
    assert!(matches!(
        verify_findings(
            "INCOMPLETE",
            &[Finding {
                code: "c4_scan_incomplete".into(),
                disposition: "pending".into(),
                subject: "resources".into()
            }]
        ),
        Err(no_readers::Outcome::Pending { .. })
    ));
    for findings in [
        vec![refused.clone(), refused.clone()],
        vec![Finding {
            code: "unrecognized".into(),
            ..refused.clone()
        }],
        vec![Finding {
            disposition: "pending".into(),
            ..refused.clone()
        }],
        vec![
            Finding {
                code: "c4_w1_present".into(),
                ..refused.clone()
            },
            refused.clone(),
        ],
    ] {
        assert!(matches!(
            verify_findings("REFUSED", &findings),
            Err(no_readers::Outcome::Pending { .. })
        ));
    }
}

struct Composition {
    world: VectorWorld,
    campaign: NoReadersCampaign,
    verified: VerifiedEnrollment,
    plan: closure::Plan,
    bytes: Vec<u8>,
}

impl Composition {
    fn new(wrong_seed_authorization: bool) -> Self {
        Self::with_staged_check(wrong_seed_authorization, |_, _, _, _| {})
    }

    fn with_staged_check(
        wrong_seed_authorization: bool,
        before_claim: impl FnOnce(&mut VectorWorld, &Objects, &Intent, &TransferLanded),
    ) -> Self {
        Self::with_staged_claim(wrong_seed_authorization, "suffix", before_claim)
    }

    fn with_staged_claim(
        wrong_seed_authorization: bool,
        claim_attempt: &str,
        before_claim: impl FnOnce(&mut VectorWorld, &Objects, &Intent, &TransferLanded),
    ) -> Self {
        use crate::server::{
            authority::AuthorityStore, cloud_backup as cloud, credentials,
            reader_apply::enrollment, tenants, writer_authority::image, writer_fence::first_head,
        };
        let mut world = VectorWorld::new();
        let prefix = world.binding.scope.authority.prefix.clone();
        let tenant = world.binding.scope.tenant_id.clone();
        let target_bytes = serde_json::to_vec(&json!({
            "account": world.binding.archive.account,
            "container": world.binding.archive.container,
            "coordination_container": world.binding.scope.authority.container,
            "prefix": prefix,
        }))
        .unwrap();
        let archive = Arc::new(Memory::default());
        let sets = cloud::Sets::new(
            world.authority.clone(),
            archive.clone(),
            false,
            prefix.clone(),
        );
        let authority = AuthorityStore::new(world.authority.clone(), prefix.clone());
        let guards = guard::Guards::new(world.authority.clone(), &prefix);
        let staging = tempfile::tempdir().unwrap();
        let config =
            seed::SeedConfig::new(3, seed::Encryption::None, br#"{"mode":"empty"}"#).unwrap();
        b1::approved_publish(
            &seed::bootstrap::Publish {
                authority: &authority,
                sets: &sets,
                guards: &guards,
                policy: &cloud::fake::policy_capture(),
                installation: "installation",
                scope: "scope",
                staging: staging.path(),
                seed_id: &"a".repeat(32),
                config: &config,
            },
            &b1::AbsentSeedApproval::new(tenant.clone(), "absent-v1").unwrap(),
            &target_bytes,
        )
        .unwrap();
        let seeded = authority.read().unwrap();
        let mut ha = sets
            .open_archive_ha_at(seeded.record.head.as_ref().unwrap())
            .unwrap()
            .manifest;
        world.binding.scope.lineage = seeded.record.lineage;
        world.binding.archive_target_digest.value = sha256_hex(&target_bytes);

        let memory = Arc::new(Memory::default());
        world.operations = Operations::new(
            memory.clone(),
            world.binding.scope.operations.prefix.trim_end_matches('/'),
        );
        let objects = Objects::new(memory.clone(), "control/state.json");
        let deployments = Deployments::new(
            memory.clone(),
            "control/state.json",
            &world.operations.prefix,
        );
        let (credentials, _) = credentials::tests::issued(&[], 0x77);
        objects
            .create(
                Snapshot::import(
                    &credentials,
                    Some(&tenants::Store::for_test(vec![tenants::Tenant::for_test(
                        &tenant, None,
                    )])),
                )
                .unwrap(),
                VECTOR_NOW,
            )
            .unwrap();
        let transfer_authority = transfer::Authority::new(
            world.authority.clone(),
            &prefix,
            &format!(
                "{}/{}",
                world.binding.scope.authority.endpoint, world.binding.scope.authority.container
            ),
        );
        let report = transfer::report(&objects, &transfer_authority, &tenant).unwrap();
        let mut target = report["target"].clone();
        target["target_id"] = "dedicated".into();
        target["app_resource_id"] = format!(
            "{}/providers/Microsoft.App/containerApps/writer",
            world.binding.resource_group_id
        )
        .into();
        target["environment_resource_id"] = format!(
            "{}/providers/Microsoft.App/managedEnvironments/env",
            world.binding.resource_group_id
        )
        .into();
        target["route_receipt_digest"] = "a".repeat(64).into();
        let payload = Payload::Transfer {
            tenant_id: tenant.clone(),
            target: serde_json::from_value(target).unwrap(),
            acknowledgement: TransferAcknowledgement {
                report_id: report["report"]["report_id"].as_str().unwrap().into(),
                expected_epoch: DecimalU64::from(report["report"]["epoch"].as_u64().unwrap()),
                expected_revision: report["report"]["revision"].as_str().unwrap().into(),
            },
        };
        let intent = world
            .operations
            .accept("admin", "transfer", &payload, &[], VECTOR_NOW)
            .unwrap()
            .intent;
        let Payload::Transfer { target, .. } = &intent.payload else {
            unreachable!()
        };
        let checked = transfer::check(&transfer_authority, &tenant, target).unwrap();
        transfer::reserve(&world.operations, &objects, &intent, &checked, VECTOR_NOW).unwrap();
        transfer::bind(&world.operations, &objects, &transfer_authority, &intent).unwrap();
        let transferred = transfer::work(
            deployments.slots(),
            &world.operations,
            &transfer_authority,
            &intent,
            "prefix",
        )
        .unwrap();
        transfer::record(&world.operations, &intent, &transferred).unwrap();
        let landed = transfer::landed(&world.operations, &intent)
            .unwrap()
            .unwrap();
        let predecessor = world
            .operations
            .suffix_predecessor(&intent.operation_id)
            .unwrap();
        let reservation = crate::server::failover::operations::phase_two::reservation_context::resolve_suffix_reservation(
                (memory.clone(), format!("{}/failover/", world.operations.prefix)),
                landed.phase_two_id(), target, landed.receipt()).unwrap();
        let prepared = authority.read().unwrap();
        let (claim, _) = authority.claim(&prepared, VECTOR_NOW).unwrap();
        let uploads: Vec<_> = ha
            .manifest
            .objects
            .iter()
            .map(|entry| {
                cloud::Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    archive
                        .raw(&format!(
                            "{prefix}sets/{}/objects/{}",
                            ha.manifest.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        ha.manifest.set_id = cloud::new_set_id(VECTOR_NOW).unwrap();
        ha.authority.epoch = claim.epoch;
        ha.authority.writer_id = claim.writer_id.clone();
        sets.publish_ha(
            &authority,
            &claim,
            &ha,
            &uploads,
            VECTOR_NOW,
            &cloud::fake::open,
        )
        .unwrap();
        let observed = authority.read().unwrap();
        let record = &observed.record;
        let base = record.base.as_ref().unwrap();
        let receipt = serde_json::to_vec(&image::Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: image::AttemptRecord {
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                target: serde_json::from_slice(&target_bytes).unwrap(),
                epoch: record.epoch,
                nonce: "b".repeat(32),
                revision: prepared.record.revision,
                etag: prepared.etag,
                base: image::BaseRef {
                    set_id: base.set_id.clone(),
                    epoch: base.epoch,
                    sequence: base.sequence,
                    manifest_sha256: base.manifest_sha256.clone(),
                },
            },
            writer_id: record.writer_id.clone().unwrap(),
            claim_epoch: record.epoch,
            claim_revision: "c".repeat(32),
            claimed_unix_ms: VECTOR_NOW,
        })
        .unwrap();
        world
            .authority
            .put(
                &image::coordination_name(&prefix, record.epoch, "claim.json"),
                &receipt,
                Cond::Create,
            )
            .unwrap();
        let first = first_head::FirstHead {
            schema: "vlite.writer-first-head/1".into(),
            epoch: record.epoch,
            writer_id: record.writer_id.clone().unwrap(),
            attempt_nonce: "b".repeat(32),
            claim_receipt_sha256: sha256_hex(&receipt),
            head: record.head.clone().unwrap(),
            head_revision: record.revision.clone(),
            head_etag: observed.etag,
            memory_binding_generation: 0,
        }
        .encode()
        .unwrap();
        world
            .authority
            .put(
                &first_head::first_head_name(&prefix, record.epoch),
                &first,
                Cond::Create,
            )
            .unwrap();
        let verified =
            enrollment::verify(&sets, &prefix, &target_bytes, enrollment::Expect::default())
                .unwrap();
        let origin = b1::ResolvedSeedOrigin::from_transfer(
            &sets,
            &tenant,
            &target.installation_id,
            &target.scope_id,
            &target.lineage,
            &target_bytes,
        );
        let proof = b1::load_no_readers_authorization(&origin).unwrap();
        let bytes = world.authority.raw(&proof.reference().name).unwrap();
        let t = verified.target();
        let plan = closure::Plan {
            binding: closure::Binding {
                operation: intent.operation_id.clone(),
                lifecycle_generation: world
                    .operations
                    .binding(&intent.operation_id)
                    .unwrap()
                    .unwrap()
                    .lifecycle_generation,
                epoch: t.epoch,
                writer: t.writer_id.clone(),
                nonce: t.startup_attempt_nonce.clone(),
                binding_generation: t.memory_binding_generation,
                authority: closure::Authority::NoReadersAuthorization(proof.reference().clone()),
            },
            inventory: closure::Inventory {
                revision: "d".repeat(64),
                configuration_sha256: proof.configuration_sha256().into(),
                desired: 0,
                old: vec![],
                successors: vec![],
                current: vec![],
                replacement: vec![],
                inflight: vec![],
                restores: vec![],
                writer_roots: vec![],
            },
            route: closure::Route {
                generation: 1,
                sha256: "e".repeat(64),
                readers: vec![],
                binding_generation: t.memory_binding_generation,
            },
        };
        let mut foundation: Foundation = decode_canonical(VECTOR_FOUNDATION).unwrap();
        foundation.binding = world.binding.clone();
        foundation.binding_digest = tagged("vlite.s8-c4-binding/1", &world.binding).unwrap();
        foundation.seed_authorization = world.publish(if wrong_seed_authorization {
            b"another retained authorization"
        } else {
            &bytes
        });
        world.foundation_ref = world.publish(&canonical(&foundation).unwrap());
        let mut live: Live = decode_canonical(VECTOR_LIVE).unwrap();
        live.foundation = world.foundation_ref.clone();
        live.foundation_digest = tagged(C4_FOUNDATION_SCHEMA, &foundation).unwrap();
        live.binding_digest = foundation.binding_digest;
        live.stage = C4Stage::SuffixLive(Box::new(SuffixLiveStage {
            operation_id: intent.operation_id.clone(),
            attempt_id: "suffix".into(),
            fence: predecessor.fence() + 1,
            reservation: world.publish(&memory.raw(reservation.reservation_id()).unwrap()),
        }));
        world.live_ref = world.publish(&canonical(&live).unwrap());
        before_claim(&mut world, &objects, &intent, &landed);
        let owned = world
            .operations
            .claim_suffix(&objects, &intent, claim_attempt, &landed, &predecessor)
            .unwrap();
        let identity = owned
            .identity(
                &landed,
                &IdentityContext {
                    reservation_id: reservation.reservation_id().into(),
                    reservation_generation: reservation.generation(),
                    context_digest: "d".repeat(64),
                    measurement_profile: "measurement-v1".into(),
                },
            )
            .unwrap();
        world
            .operations
            .append_suffix_event(
                &owned,
                &contract::SuffixEvent::LandedBound {
                    identity,
                    receipt: contract::ReceiptRef {
                        locator: "retained-transfer".into(),
                        digest: landed.receipt().into(),
                        revision: "native-etag".into(),
                    },
                },
            )
            .unwrap();
        let invocation = TrustedInvocation::for_test(
            &world.operations,
            VECTOR_NOW,
            world.binding.clone(),
            target_bytes,
            sets,
            StorePair::for_test(
                world.authority.clone(),
                world.binding.scope.authority.clone(),
            ),
            StorePair::for_test(memory, world.binding.scope.operations.clone()),
            StorePair::for_test(archive, world.binding.archive.clone()),
            world.evidence_pair.clone(),
            super::super::trusted_invocation::C4Refs::for_test(
                world.foundation_ref.clone(),
                world.live_ref.clone(),
            ),
        )
        .unwrap();
        let campaign = invocation
            .claimed(objects, intent, landed, owned)
            .unwrap()
            .no_readers_campaign();
        Self {
            world,
            campaign,
            verified,
            plan,
            bytes,
        }
    }

    fn sources(&self) -> NoReaderSources<'_> {
        let held = self.campaign.held();
        let mut sources = self
            .world
            .operations
            .no_reader_sources(held.objects(), held.intent(), held.owned())
            .unwrap();
        sources.invocation = Some(self.campaign.invocation());
        sources
    }
}

fn staged_verify(
    world: &VectorWorld,
    invocation: &TrustedInvocation,
    intent: &Intent,
    attempt_id: &str,
    fence: u64,
) -> no_readers::Result<VerifiedCampaignC4> {
    world.operations.verify_campaign_c4(
        invocation.evidence().store().as_ref(),
        invocation.binding(),
        invocation.c4().foundation(),
        invocation.c4().live(),
        C4Expected::StagedSuffix {
            invocation,
            intent,
            attempt_id,
            fence,
        },
    )
}

fn retained_objects(store: &dyn ObjectStore) -> Vec<(String, Vec<u8>, String)> {
    store
        .list("")
        .unwrap()
        .into_iter()
        .map(|name| {
            let blob = store.get(&name, MAX_BYTES).unwrap();
            (name, blob.bytes, blob.etag)
        })
        .collect()
}

fn republish_staged(world: &mut VectorWorld, live: &mut Live) {
    let evidence = Evidence {
        pair: &world.evidence_pair,
    };
    let mut foundation: Foundation =
        decode_canonical(&evidence.read(&world.foundation_ref, MAX_BYTES).unwrap()).unwrap();
    foundation.binding = world.binding.clone();
    foundation.binding_digest = tagged("vlite.s8-c4-binding/1", &world.binding).unwrap();
    world.foundation_ref = world.publish(&canonical(&foundation).unwrap());
    live.foundation = world.foundation_ref.clone();
    live.foundation_digest = tagged(C4_FOUNDATION_SCHEMA, &foundation).unwrap();
    live.binding_digest = foundation.binding_digest;
    world.live_ref = world.publish(&canonical(live).unwrap());
}

#[test]
fn staged_suffix_checks_trusted_stage_scope_and_reservation_without_writes() {
    Composition::with_staged_check(false, |world, _, intent, _| {
        let binding = world.binding.clone();
        let foundation = world.foundation_ref.clone();
        let live_ref = world.live_ref.clone();
        let original: Live = decode_canonical(
            &Evidence {
                pair: &world.evidence_pair,
            }
            .read(&live_ref, MAX_BYTES)
            .unwrap(),
        )
        .unwrap();
        let C4Stage::SuffixLive(original_stage) = &original.stage else {
            unreachable!()
        };
        for mutation in 0..11 {
            world.binding = binding.clone();
            world.foundation_ref = foundation.clone();
            let mut live = original.clone();
            let C4Stage::SuffixLive(stage) = &mut live.stage else {
                unreachable!()
            };
            match mutation {
                0 => stage.operation_id = "f".repeat(32),
                1 => stage.attempt_id = "another-attempt".into(),
                2 => stage.fence += 1,
                3 => world.binding.scope.tenant_id = "f".repeat(32),
                4 => world.binding.scope.installation_id.push_str("-other"),
                5 => world.binding.scope.scope_id.push_str("-other"),
                6 => world.binding.scope.lineage = "f".repeat(16),
                7 => world.binding.scope.authority.container = "another-authority".into(),
                8 => {
                    world.binding.scope.authority.prefix.push_str("another/");
                    world.binding.archive.prefix = world.binding.scope.authority.prefix.clone();
                }
                9 => stage.reservation = world.publish(b"wrong reservation bytes"),
                _ => {
                    live.stage = C4Stage::SeedPreflight {
                        seed_intent: stage.reservation.clone(),
                        seed_receipt: stage.reservation.clone(),
                    }
                }
            }
            republish_staged(world, &mut live);
            let invocation = world.invocation(&world.foundation_ref, &world.live_ref, VECTOR_NOW);
            let before = retained_objects(world.operations.store.as_ref());
            let result = staged_verify(world, &invocation, intent, "suffix", original_stage.fence);
            assert!(
                matches!(result, Err(no_readers::Outcome::Refused { .. })),
                "staged mutation {mutation} must refuse: {result:?}"
            );
            if (3..=8).contains(&mutation) {
                assert!(
                    matches!(result, Err(no_readers::Outcome::Refused { ref reason, .. })
                    if reason == "C4 suffix scope differs from the held Transfer"),
                    "scope mutation {mutation} must reach the authentic Transfer comparison: {result:?}"
                );
            }
            assert_eq!(
                retained_objects(world.operations.store.as_ref()),
                before,
                "staged refusal {mutation} must write nothing"
            );
        }
        world.binding = binding;
        world.foundation_ref = foundation;
        world.live_ref = live_ref;
    });
}

#[test]
fn staged_suffix_consumes_once_then_live_verification_adopts_exact_readback() {
    let fixture = Composition::with_staged_check(false, |world, objects, intent, _| {
        let invocation = world.invocation(&world.foundation_ref, &world.live_ref, VECTOR_NOW);
        let before = retained_objects(world.operations.store.as_ref());
        let fence = world
            .operations
            .suffix_predecessor(&intent.operation_id)
            .unwrap()
            .fence()
            + 1;
        let stage = staged_verify(world, &invocation, intent, "suffix", fence)
            .expect("staged C4 must verify before the suffix claim")
            .stage;
        let live: Live = decode_canonical(
            &Evidence {
                pair: &world.evidence_pair,
            }
            .read(&world.live_ref, MAX_BYTES)
            .unwrap(),
        )
        .unwrap();
        assert_eq!(stage, live.stage);
        let after = retained_objects(world.operations.store.as_ref());
        assert_eq!(after.len(), before.len() + 1);
        for object in &before {
            assert!(
                after.contains(object),
                "staging must not modify existing objects"
            );
        }
        assert_eq!(
            after
                .iter()
                .filter(|object| !before.contains(object))
                .count(),
            1
        );
        assert!(
            after
                .iter()
                .any(|object| object.0.contains("/c4-invocations/"))
        );
        assert!(
            world
                .operations
                .journal(&intent.operation_id)
                .unwrap()
                .suffix
                .is_none()
        );
        assert!(
            objects
                .read()
                .unwrap()
                .0
                .record_for(&intent.tenant_id)
                .is_none()
        );
        staged_verify(world, &invocation, intent, "suffix", fence).unwrap();
        assert_eq!(retained_objects(world.operations.store.as_ref()), after);

        let mut other = live;
        let C4Stage::SuffixLive(stage) = &mut other.stage else {
            unreachable!()
        };
        stage.attempt_id = "different-stage".into();
        let reference = world.publish(&canonical(&other).unwrap());
        let conflicting = world.invocation(&world.foundation_ref, &reference, VECTOR_NOW);
        assert!(matches!(
            staged_verify(world, &conflicting, intent, "different-stage", fence),
            Err(no_readers::Outcome::Refused { .. })
        ));
        assert_eq!(retained_objects(world.operations.store.as_ref()), after);
    });
    let invocation = fixture.campaign.invocation();
    let before = retained_objects(fixture.world.operations.store.as_ref());
    fixture
        .world
        .operations
        .verify_campaign_c4(
            invocation.evidence().store().as_ref(),
            invocation.binding(),
            invocation.c4().foundation(),
            invocation.c4().live(),
            C4Expected::SuffixLive {
                sources: &fixture.sources(),
            },
        )
        .expect("post-claim suffix C4 must adopt the staged consumption");
    assert_eq!(
        retained_objects(fixture.world.operations.store.as_ref()),
        before
    );
}

#[test]
fn staged_suffix_missing_landed_transfer_is_unreadable_without_writes() {
    Composition::with_staged_check(false, |world, _, intent, landed| {
        let name = format!(
            "{}/failover/failover-operations/{}.json",
            world.operations.prefix,
            landed.phase_two_id()
        );
        let store = world.operations.store.as_ref();
        let retained = store.get(&name, MAX_BYTES).unwrap();
        store.delete(&name).unwrap();
        assert!(
            transfer::landed(&world.operations, intent)
                .unwrap()
                .is_none()
        );
        let before = retained_objects(store);
        let invocation = world.invocation(&world.foundation_ref, &world.live_ref, VECTOR_NOW);
        let fence = world
            .operations
            .suffix_predecessor(&intent.operation_id)
            .unwrap()
            .fence()
            + 1;
        assert!(
            matches!(
                staged_verify(world, &invocation, intent, "suffix", fence),
                Err(no_readers::Outcome::Pending {
                    category: no_readers::Category::Unreadable,
                    ..
                })
            ),
            "a missing landed Transfer must remain unreadable"
        );
        assert_eq!(
            retained_objects(store),
            before,
            "not-landed staging must write nothing"
        );
        store.put(&name, &retained.bytes, Cond::Create).unwrap();
    });
}

#[test]
fn staged_suffix_claim_must_match_both_staged_attempt_and_fence() {
    for different_attempt in [true, false] {
        let fixture = Composition::with_staged_claim(
            false,
            if different_attempt {
                "different-claim"
            } else {
                "suffix"
            },
            |world, _, intent, _| {
                let mut live: Live = decode_canonical(
                    &Evidence {
                        pair: &world.evidence_pair,
                    }
                    .read(&world.live_ref, MAX_BYTES)
                    .unwrap(),
                )
                .unwrap();
                let C4Stage::SuffixLive(stage) = &mut live.stage else {
                    unreachable!()
                };
                if !different_attempt {
                    stage.fence += 1;
                }
                let fence = stage.fence;
                world.live_ref = world.publish(&canonical(&live).unwrap());
                let invocation =
                    world.invocation(&world.foundation_ref, &world.live_ref, VECTOR_NOW);
                staged_verify(world, &invocation, intent, "suffix", fence).unwrap();
            },
        );
        let invocation = fixture.campaign.invocation();
        let before = retained_objects(fixture.world.operations.store.as_ref());
        assert!(
            matches!(
                fixture.world.operations.verify_campaign_c4(
                    invocation.evidence().store().as_ref(),
                    invocation.binding(),
                    invocation.c4().foundation(),
                    invocation.c4().live(),
                    C4Expected::SuffixLive {
                        sources: &fixture.sources()
                    },
                ),
                Err(no_readers::Outcome::Refused { .. })
            ),
            "claim mismatch (attempt={different_attempt}) must refuse"
        );
        assert_eq!(
            retained_objects(fixture.world.operations.store.as_ref()),
            before
        );
    }
}

#[test]
fn published_route_history_refuses_integrated_no_readers_authorization() {
    use crate::server::control_state::{self, ResourceOwner};
    use crate::server::failover::operations::phase_two::lifecycle::suffix::driver::RoutePlan;
    let fixture = Composition::new(false);
    let held = fixture.campaign.held();
    let owner = ResourceOwner::of(held.owned());
    let check = || fixture.world.operations.suffix_holds(held.owned());
    held.objects()
        .take_over_suffix(&held.intent().tenant_id, &owner, VECTOR_NOW, check)
        .unwrap();
    let route =
        control_state::Route::dedicated_for_test(&held.intent().tenant_id, held.landed().epoch());
    let plan = RoutePlan {
        tenant: held.intent().tenant_id.clone(),
        operation_id: held.intent().operation_id.clone(),
        lifecycle_generation: held.owned().lifecycle_generation(),
        expected_route: None,
        route,
        route_generation: held.objects().read().unwrap().0.generation() + 1,
        proof_digest: "f".repeat(64),
    };
    held.objects()
        .publish_suffix_route(&owner, &plan, VECTOR_NOW, check)
        .unwrap();
    let history = held
        .objects()
        .no_reader_route_history(&plan.tenant, &plan.operation_id, plan.lifecycle_generation)
        .unwrap();
    assert_eq!(history.links.len(), 1);
    assert_eq!(
        history.current,
        Some(control_state::route_digest(&plan.route))
    );
    assert!(
        matches!(
            fixture
                .sources()
                .reload_inventory(fixture.campaign.invocation()),
            Err(no_readers::Outcome::Refused { .. })
        ),
        "a published route cannot become an empty no-links history"
    );
    assert!(
        fixture
            .world
            .operations
            .no_readers_authorizer(fixture.campaign.clone())
            .authorize(&fixture.bytes, &fixture.verified, &fixture.plan)
            .is_err()
    );
}

#[test]
fn integrated_manifest_readback_tamper_refuses_no_readers_authorization() {
    let fixture = Composition::new(false);
    let authority = fixture.world.authority.clone();
    let tamper = authority.clone();
    authority.hook(Op::Put, "/inventories/", move || {
        let readback = tamper.clone();
        tamper.hook(Op::Get, "/inventories/", move || {
            let name = readback
                .names()
                .into_iter()
                .find(|name| name.contains("/inventories/"))
                .unwrap();
            readback.set_raw(&name, b"tampered inventory manifest");
        });
    });
    let result = fixture
        .world
        .operations
        .no_readers_authorizer(fixture.campaign.clone())
        .authorize(&fixture.bytes, &fixture.verified, &fixture.plan);
    assert!(
        matches!(result, Err(ClosureError::Invalid(_))),
        "altered manifest readback must never issue VerifiedNoReaders"
    );
    let name = authority
        .names()
        .into_iter()
        .find(|name| name.contains("/inventories/"))
        .expect("manifest persistence was reached");
    assert_eq!(
        authority.raw(&name).unwrap(),
        b"tampered inventory manifest"
    );
}

#[test]
fn approved_empty_composition_reaches_real_suffix_c4_and_r_history() {
    let fixture = Composition::new(false);
    let invocation = fixture.campaign.invocation();
    fixture
        .world
        .operations
        .verify_campaign_c4(
            invocation.evidence().store().as_ref(),
            invocation.binding(),
            invocation.c4().foundation(),
            invocation.c4().live(),
            C4Expected::SuffixLive {
                sources: &fixture.sources(),
            },
        )
        .expect("fixture-retained reservation must pass the real resolver and suffix C4");
    fixture
        .sources()
        .reload_inventory(invocation)
        .expect("R's real history lets WP-B3 reload and persist the inventory");
    let authorizer = fixture
        .world
        .operations
        .no_readers_authorizer(fixture.campaign.clone());
    authorizer
        .authorize(&fixture.bytes, &fixture.verified, &fixture.plan)
        .expect("approved-empty composition reaches VerifiedNoReaders");
    fixture
        .world
        .evidence
        .memory
        .remove(&format!("retained/{}", fixture.world.live_ref.name));
    assert!(matches!(
        authorizer.authorize(&fixture.bytes, &fixture.verified, &fixture.plan),
        Err(ClosureError::Changed(_))
    ));
}

#[test]
fn approved_empty_authorizer_composition_reaches_verified_no_readers() {
    let fixture = Composition::new(false);
    let authorizer = fixture
        .world
        .operations
        .no_readers_authorizer(fixture.campaign.clone());
    let proof = authorizer
        .authorize(&fixture.bytes, &fixture.verified, &fixture.plan)
        .expect("approved-empty composition must reach VerifiedNoReaders");
    let closure::Authority::NoReadersAuthorization(expected) = &fixture.plan.binding.authority
    else {
        unreachable!()
    };
    assert_eq!(proof.authorization(), expected);
    assert_eq!(
        proof.configuration_sha256(),
        fixture.plan.inventory.configuration_sha256
    );
}

#[test]
fn authorizer_refuses_nonempty_current_and_replacement_with_b1_configuration() {
    let fixture = Composition::new(false);
    let authorizer = fixture
        .world
        .operations
        .no_readers_authorizer(fixture.campaign.clone());
    for replacement in [false, true] {
        let mut plan = fixture.plan.clone();
        let reference = closure::ReferenceClosure {
            head: crate::server::authority::AuthorityStore::new(
                fixture.world.authority.clone(),
                fixture.world.binding.scope.authority.prefix.clone(),
            )
            .read()
            .unwrap()
            .record
            .head
            .unwrap(),
            manifest: match &plan.binding.authority {
                closure::Authority::NoReadersAuthorization(reference) => reference.clone(),
                _ => unreachable!(),
            },
            segments: vec![],
            index: None,
        };
        if replacement {
            plan.inventory.replacement.push(reference);
        } else {
            plan.inventory.current.push(reference);
        }
        assert!(matches!(
            authorizer.authorize(&fixture.bytes, &fixture.verified, &plan),
            Err(ClosureError::Invalid(
                "seed authorization refused: Configuration"
            ))
        ));
    }
}

#[test]
fn authorizer_compares_c4_seed_authorization_before_inventory_reload() {
    let fixture = Composition::new(true);
    let authorizer = fixture
        .world
        .operations
        .no_readers_authorizer(fixture.campaign.clone());
    assert!(matches!(
        authorizer.authorize(&fixture.bytes, &fixture.verified, &fixture.plan),
        Err(ClosureError::Invalid(
            "C4 binds different seed authorization bytes"
        ))
    ));
}

/// DD-009 E7 item 9: the B+K pair over K's production backend.
#[path = "no_reader_sources_bk_tests.rs"]
pub(super) mod bk_composition;
