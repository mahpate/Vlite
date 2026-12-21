//! design-tenant-provisioning EPIC-001 (ITEM-001..003): offline proofs over
//! the existing fake `ObjectStore`. No cloud dispatch happens here.
use super::*;
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use crate::server::control_state::{Edit, Route, Slot};
use crate::server::{credentials, tenants};
use serde_json::{Value, json};
use std::sync::Arc;

const CONTROL: &str = "control/state.json";
const PREFIX: &str = "provisioning";
const ADMIN: &str = "admin-aaaaaaaa";
const KEY: &str = "onboard-contoso-2026-11-22";
const T: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "fedcba9876543210fedcba9876543210";
const NOW: u64 = 1_700_000_000_000;
const PROFILE: &[u8] = br#"{"resources":[{"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer","ownership":"owned","body":{"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}}}]}"#;
const INIT: &[u8] = br#"{"dimension":"from-approved-profile"}"#;
const APP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer";

fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn create_payload(name: &str) -> Payload {
    Payload::Create {
        name: name.into(),
        max_vectors: Some(1000),
        writer_profile: sha(PROFILE),
        initialization: sha(INIT),
        resources: vec![APP.into()],
        secret_versions: vec!["archive-sas@3".into()],
        archive_target: None,
    }
}

fn create_with(name: &str, profile: &str) -> Payload {
    let mut payload = create_payload(name);
    let Payload::Create { writer_profile, .. } = &mut payload else {
        unreachable!()
    };
    *writer_profile = profile.into();
    payload
}

fn contents() -> Vec<Vec<u8>> {
    vec![PROFILE.to_vec(), INIT.to_vec()]
}

struct World {
    memory: Arc<Memory>,
    ops: Operations,
    objects: Objects,
    credentials: credentials::Store,
    tenants: tenants::Store,
    tokens: Vec<String>,
}

/// Control state with tenants `T` and `OTHER`; `OTHER` is routed shared.
fn world() -> World {
    let (credentials, tokens) = credentials::tests::issued(
        &[("aaaaaaaaaaaa", Some(T)), ("bbbbbbbbbbbb", Some(OTHER))],
        0x77,
    );
    let tenants = tenants::Store::for_test(vec![
        tenants::Tenant::for_test(T, None),
        tenants::Tenant::for_test(OTHER, None),
    ]);
    let memory = Arc::new(Memory::default());
    let objects = Objects::new(memory.clone(), CONTROL);
    objects
        .create(
            Snapshot::import(&credentials, Some(&tenants))
                .unwrap()
                .with_directory(vec![Route::shared_for_test(OTHER)]),
            NOW,
        )
        .unwrap();
    World {
        ops: Operations::new(memory.clone(), PREFIX),
        objects,
        memory,
        credentials,
        tenants,
        tokens,
    }
}

impl World {
    fn accept(&self, key: &str, payload: &Payload) -> Result<Accepted, ApiError> {
        self.ops.accept(ADMIN, key, payload, &contents(), NOW)
    }

    /// A `create` intent retargeted at the existing tenant `T`: it stands in
    /// for EPIC-002's adapter, which creates tenant metadata from the
    /// persisted ID (out of EPIC-001 scope).
    fn intent_for_t(&self, key: &str) -> Intent {
        let mut intent = self.accept(key, &create_payload("contoso")).unwrap().intent;
        intent.tenant_id = T.into();
        intent
    }

    fn snapshot(&self) -> Snapshot {
        self.objects.read().unwrap().0
    }

    fn intent_raw(&self, operation_id: &str) -> Vec<u8> {
        self.memory
            .raw(&format!("{PREFIX}/operations/{operation_id}/intent.json"))
            .unwrap()
    }
}

fn writer_route(tenant: &str) -> Route {
    Route {
        reader: None,
        ..Route::dedicated_for_test(tenant, 1)
    }
}

fn prefixed(memory: &Memory) -> Vec<String> {
    memory
        .names()
        .into_iter()
        .filter(|name| name.starts_with(PREFIX))
        .collect()
}

// ------------------------------------------------------------- ITEM-001

// The dashboard hashes profile contents in JS (tests/admin_tools.test.cjs pins the same hex for these bytes).
#[test]
fn content_digest_is_plain_lowercase_sha256_of_the_bytes() {
    let sample = "\u{FEFF}line1\r\nna\u{EF}ve \u{2013} \u{65E5}\u{672C} \u{1F600}\r\n";
    assert_eq!(
        sha256_hex(sample.as_bytes()),
        "e07ad4b95327338923a222fd2dabade046c608d400549667038c9a51f046d3fa"
    );
}

#[test]
fn identical_retry_returns_the_same_operation_and_tenant() {
    let w = world();
    let first = w.accept(KEY, &create_payload("contoso")).unwrap();
    assert!(!first.duplicate);
    let again = w.accept(KEY, &create_payload("contoso")).unwrap();
    assert!(again.duplicate);
    assert_eq!(again.intent, first.intent);
    assert_eq!(first.intent.tenant_id.len(), 32);
    assert_eq!(first.intent.kind(), Kind::Create);
    let intents = prefixed(&w.memory)
        .into_iter()
        .filter(|name| name.ends_with("intent.json"))
        .count();
    assert_eq!(intents, 1);
}

#[test]
fn conflicting_retry_is_refused_and_changes_nothing() {
    let w = world();
    let first = w.accept(KEY, &create_payload("contoso")).unwrap();
    let before = w.memory.names();
    let raw = w.intent_raw(&first.intent.operation_id);
    let error = w.accept(KEY, &create_payload("fabrikam")).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "operation_request_conflict");
    assert_eq!(w.memory.names(), before);
    assert_eq!(w.intent_raw(&first.intent.operation_id), raw);
}

#[test]
fn key_is_bound_per_principal_and_never_stored_in_plaintext() {
    let w = world();
    let mine = w.accept(KEY, &create_payload("contoso")).unwrap().intent;
    let theirs = w
        .ops
        .accept(
            "admin-bbbbbbbb",
            KEY,
            &create_payload("fabrikam"),
            &contents(),
            NOW,
        )
        .unwrap()
        .intent;
    assert_ne!(mine.operation_id, theirs.operation_id);
    assert_ne!(mine.tenant_id, theirs.tenant_id);
    let raw = String::from_utf8(w.intent_raw(&mine.operation_id)).unwrap();
    assert!(!raw.contains(KEY));
    assert!(raw.contains(&mine.idempotency_key_digest));
}

#[test]
fn concurrent_same_key_requests_allocate_one_tenant() {
    let w = world();
    let racer = Operations::new(w.memory.clone(), PREFIX);
    let won = Arc::new(std::sync::Mutex::new(None));
    let slot = won.clone();
    w.memory.hook(Op::Put, "intent.json", move || {
        let accepted = racer
            .accept(ADMIN, KEY, &create_payload("contoso"), &contents(), NOW)
            .unwrap();
        *slot.lock().unwrap() = Some(accepted.intent);
    });
    let lost = w.accept(KEY, &create_payload("contoso")).unwrap();
    let winner = won.lock().unwrap().clone().unwrap();
    assert!(lost.duplicate);
    assert_eq!(lost.intent, winner);
}

#[test]
fn concurrent_conflicting_request_loses_with_conflict() {
    let w = world();
    let racer = Operations::new(w.memory.clone(), PREFIX);
    w.memory.hook(Op::Put, "intent.json", move || {
        racer
            .accept(ADMIN, KEY, &create_payload("fabrikam"), &contents(), NOW)
            .unwrap();
    });
    let error = w.accept(KEY, &create_payload("contoso")).unwrap_err();
    assert_eq!(error.code, "operation_request_conflict");
}

#[test]
fn ambiguous_intent_write_is_resolved_by_readback_not_blind_retry() {
    // Applied but unacknowledged: the readback is the persisted intent.
    let w = world();
    w.memory.fault(Op::Put, "intent.json", Fault::After, 0, 1);
    let applied = w.accept(KEY, &create_payload("contoso")).unwrap();
    assert!(!applied.duplicate);
    assert_eq!(
        w.accept(KEY, &create_payload("contoso")).unwrap().intent,
        applied.intent
    );

    // Not applied: reported as indeterminate; a same-key retry is safe.
    let w = world();
    w.memory.fault(Op::Put, "intent.json", Fault::Before, 0, 1);
    let error = w.accept(KEY, &create_payload("contoso")).unwrap_err();
    assert_eq!(error.code, "operation_indeterminate");
    let retried = w.accept(KEY, &create_payload("contoso")).unwrap();
    assert!(!retried.duplicate);
}

#[test]
fn recovery_needs_only_the_operation_id_and_retained_content() {
    let w = world();
    let accepted = w.accept(KEY, &create_payload("contoso")).unwrap().intent;
    // A fresh process with no original request and no profile catalog.
    let restarted = Operations::new(w.memory.clone(), PREFIX);
    let recovered = restarted.load(&accepted.operation_id).unwrap();
    assert_eq!(recovered.intent, accepted);
    assert_eq!(recovered.contents[&sha(PROFILE)], PROFILE);
    assert_eq!(recovered.contents[&sha(INIT)], INIT);
    assert_eq!(
        restarted.load(&"0".repeat(32)).unwrap_err().code,
        "operation_not_found"
    );
}

#[test]
fn missing_or_corrupt_retained_input_blocks_recovery() {
    for corrupt in [false, true] {
        let w = world();
        let id = w
            .accept(KEY, &create_payload("contoso"))
            .unwrap()
            .intent
            .operation_id;
        let name = format!("{PREFIX}/contents/{}", sha(PROFILE));
        if corrupt {
            w.memory.set_raw(&name, b"tampered");
        } else {
            w.memory.remove(&name);
        }
        let error = w.ops.load(&id).unwrap_err();
        assert_eq!(
            error.code, "operation_input_unavailable",
            "corrupt={corrupt}"
        );
    }
}

#[test]
fn referenced_content_must_be_supplied_exactly() {
    let w = world();
    let missing = w
        .ops
        .accept(
            ADMIN,
            KEY,
            &create_payload("contoso"),
            &[PROFILE.to_vec()],
            NOW,
        )
        .unwrap_err();
    assert_eq!(missing.status, StatusCode::UNPROCESSABLE_ENTITY);
    let mut extra = contents();
    extra.push(b"unreferenced".to_vec());
    let extra = w
        .ops
        .accept(ADMIN, KEY, &create_payload("contoso"), &extra, NOW)
        .unwrap_err();
    assert_eq!(extra.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(prefixed(&w.memory).is_empty());
}

#[test]
fn oversized_request_content_is_refused_before_any_write() {
    let w = world();
    let big = vec![b'x'; MAX_BYTES as usize + 1];
    let payload = create_with("contoso", &sha(&big));
    let error = w
        .ops
        .accept(ADMIN, KEY, &payload, &[big, INIT.to_vec()], NOW)
        .unwrap_err();
    assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(prefixed(&w.memory).is_empty());
}

#[test]
fn payloads_are_strict_and_tagged() {
    let good = json!({"kind": "set_readers", "tenant_id": T, "fleet": {"state": "absent"}});
    assert!(serde_json::from_value::<Payload>(good).is_ok());
    let rejected = [
        json!({"kind": "set_readers", "tenant_id": T, "fleet": {"state": "absent", "min_replicas": 1}}),
        json!({"kind": "set_readers", "tenant_id": T, "fleet": {"state": "present"}}),
        json!({"kind": "set_readers", "tenant_id": T, "fleet": {"state": "absent"}, "extra": 1}),
        json!({"kind": "retire", "tenant_id": T, "expected_receipt": sha(b"r"), "reason": "x", "data_disposition": "delete"}),
        json!({"kind": "launch"}),
    ];
    for raw in rejected {
        assert!(
            serde_json::from_value::<Payload>(raw.clone()).is_err(),
            "{raw}"
        );
    }
    let invalid = [
        Payload::SetReaders {
            tenant_id: T.into(),
            fleet: Fleet::Present {
                min_replicas: 3,
                max_replicas: 2,
                reader_profile: sha(PROFILE),
                scaling_rule: sha(INIT),
                read_routing: control_state::ReadRouting::Readers,
            },
        },
        Payload::SetReaders {
            tenant_id: "not-a-tenant".into(),
            fleet: Fleet::Absent {},
        },
        create_payload(""),
        create_with("x", "not-a-digest"),
    ];
    for payload in invalid {
        assert!(payload.validate().is_err(), "{payload:?}");
    }
}

/// A valid DD-009 transfer request (decision 23(a)) for tenant `T`.
fn transfer_payload() -> Payload {
    Payload::Transfer {
        tenant_id: T.into(),
        target: TargetBinding {
            target_id: "dedicated".into(),
            app_resource_id: APP.into(),
            environment_resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env".into(),
            installation_id: "installation".into(),
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
            authority_store_id: "store".into(),
            authority_prefix: "authority/".into(),
            route_receipt_digest: "a".repeat(64),
            lifecycle_generation: 2u64.into(),
        },
        acknowledgement: TransferAcknowledgement {
            report_id: "b".repeat(64),
            expected_epoch: 1u64.into(),
            expected_revision: "c".repeat(32),
        },
    }
}

/// DD-009 decision 23(a): a transfer request is strict. It names its tenant
/// and retains no content. Its target binding and acknowledgement refuse
/// unknown fields, and every field is checked before anything is persisted:
/// the target's identity, ARM resources, authority store, prefix, receipt
/// digest and lifecycle generation, and the report ID, epoch and revision
/// acknowledged.
#[test]
fn dd009_a_transfer_request_is_strict() {
    let good = transfer_payload();
    good.validate().unwrap();
    assert_eq!(good.kind(), Kind::Transfer);
    assert_eq!(good.tenant_id(), Some(T));
    assert!(good.references().is_empty());
    let raw = serde_json::to_value(&good).unwrap();
    assert_eq!(
        serde_json::from_value::<Payload>(raw.clone()).unwrap(),
        good
    );
    assert_eq!(raw["target"]["lifecycle_generation"], "2");
    for (field, extra) in [
        ("", "extra"),
        ("target", "extra"),
        ("acknowledgement", "actor"),
    ] {
        let mut raw = raw.clone();
        let object = if field.is_empty() {
            &mut raw
        } else {
            &mut raw[field]
        };
        object[extra] = json!("x");
        assert!(
            serde_json::from_value::<Payload>(raw).is_err(),
            "{field}.{extra}"
        );
    }
    type Change = fn(&mut TargetBinding, &mut TransferAcknowledgement, &mut String);
    let rows: [(&str, Change); 24] = [
        ("tenant", |_, _, tenant| *tenant = "not-a-tenant".into()),
        ("target id", |t, _, _| t.target_id = String::new()),
        ("target id charset", |t, _, _| t.target_id = "a b".into()),
        ("app", |t, _, _| t.app_resource_id = String::new()),
        ("app not ARM", |t, _, _| t.app_resource_id = "writer".into()),
        ("app whitespace", |t, _, _| t.app_resource_id.push_str(" x")),
        ("app too long", |t, _, _| {
            t.app_resource_id.push_str(&"a".repeat(1024))
        }),
        ("environment not ARM", |t, _, _| {
            t.environment_resource_id = "env".into()
        }),
        ("installation", |t, _, _| t.installation_id = String::new()),
        ("installation charset", |t, _, _| {
            t.installation_id = "a/b".into()
        }),
        ("scope", |t, _, _| t.scope_id = "a".repeat(129)),
        ("lineage", |t, _, _| t.lineage = "0123456789ABCDEF".into()),
        ("lineage length", |t, _, _| t.lineage = "0123".into()),
        ("store", |t, _, _| t.authority_store_id = String::new()),
        ("store whitespace", |t, _, _| {
            t.authority_store_id = "a store".into()
        }),
        ("prefix", |t, _, _| t.authority_prefix = "authority".into()),
        ("prefix traversal", |t, _, _| {
            t.authority_prefix = "../authority/".into()
        }),
        ("receipt digest", |t, _, _| {
            t.route_receipt_digest = "a".repeat(63)
        }),
        ("lifecycle generation", |t, _, _| {
            t.lifecycle_generation = 0u64.into()
        }),
        ("report id", |_, a, _| a.report_id = "B".repeat(64)),
        ("report id length", |_, a, _| a.report_id = "b".repeat(32)),
        ("epoch", |_, a, _| a.expected_epoch = 0u64.into()),
        ("revision", |_, a, _| a.expected_revision = "c".repeat(64)),
        ("revision case", |_, a, _| {
            a.expected_revision = "C".repeat(32)
        }),
    ];
    for (name, edit) in rows {
        let mut payload = transfer_payload();
        let Payload::Transfer {
            tenant_id,
            target,
            acknowledgement,
        } = &mut payload
        else {
            unreachable!()
        };
        edit(target, acknowledgement, tenant_id);
        let error = payload
            .validate()
            .err()
            .unwrap_or_else(|| panic!("{name}: valid"));
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "operation_request_invalid"
            ),
            "{name}"
        );
    }
    // An empty authority prefix (the record at the container root) is valid.
    let mut root = transfer_payload();
    let Payload::Transfer { target, .. } = &mut root else {
        unreachable!()
    };
    target.authority_prefix = String::new();
    root.validate().unwrap();
}

#[test]
fn stored_intent_with_unknown_fields_is_refused_on_recovery() {
    let w = world();
    let id = w
        .accept(KEY, &create_payload("contoso"))
        .unwrap()
        .intent
        .operation_id;
    let name = format!("{PREFIX}/operations/{id}/intent.json");
    let mut raw: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
    raw["plaintext_token"] = json!("vlk_secret");
    w.memory.set_raw(&name, &serde_json::to_vec(&raw).unwrap());
    assert_eq!(w.ops.load(&id).unwrap_err().code, "operation_state_invalid");
}

/// ITEM-023: operation IDs come from intent names alone, ascending, after an
/// exclusive cursor and bounded; every other name is ignored.
#[test]
fn operation_ids_are_listed_from_intent_names_in_order() {
    let w = world();
    let mut ids: Vec<String> = ["list-1", "list-2", "list-3"]
        .iter()
        .map(|key| w.accept(key, &create_payload("contoso")).unwrap().intent)
        .map(|intent| intent.operation_id)
        .collect();
    ids.sort();
    for stray in [
        format!("{PREFIX}/intent.json"),
        format!("{PREFIX}/contents/{}", sha(b"stray")),
        format!("{PREFIX}/operations/{}/journal.json", "b".repeat(32)),
        format!("{PREFIX}/operations/{}/intent.json", "A".repeat(32)),
        format!("{PREFIX}/operations/{}/intent.json", "a".repeat(33)),
        format!("{PREFIX}/operations/{}/intent.json.tmp", "c".repeat(32)),
        format!("{PREFIX}/operations/x/{}/intent.json", ids[0]),
        format!("{PREFIX}/operations/{}/actions/{}.json", ids[0], sha(b"x")),
        format!("{PREFIX}-other/operations/{}/intent.json", "d".repeat(32)),
    ] {
        w.memory.set_raw(&stray, b"{}");
    }
    let all = w.ops.ids(None, 10).unwrap();
    assert_eq!(all.ids, ids);
    assert_eq!(all.next_after, None);
    let first = w.ops.ids(None, 2).unwrap();
    assert_eq!(first.ids, ids[..2]);
    let cursor = OperationCursor::parse(first.next_after.as_deref().unwrap()).unwrap();
    let second = w.ops.ids(Some(&cursor), 10).unwrap();
    assert_eq!(second.ids, ids[2..]);
    assert_eq!(second.next_after, None);
    let legacy = OperationCursor::parse(&ids[0]).unwrap();
    assert_eq!(w.ops.ids(Some(&legacy), 1).unwrap().ids, ids[1..2]);
    let legacy_end = OperationCursor::parse(&ids[2]).unwrap();
    assert!(w.ops.ids(Some(&legacy_end), 10).unwrap().ids.is_empty());
    w.memory.fault(Op::List, PREFIX, Fault::Refuse, 0, 1);
    let error = w.ops.ids(None, 10).unwrap_err();
    assert_eq!(error.code, "operation_store_unavailable");
}

// ------------------------------------------------------------- ITEM-002

#[test]
fn legacy_snapshot_bytes_are_unchanged_without_lifecycle() {
    let w = world();
    let raw = String::from_utf8(w.memory.raw(CONTROL).unwrap()).unwrap();
    assert!(!raw.contains("lifecycle"));
    let after = w
        .objects
        .apply(
            NOW + 1,
            &Edit::Reimport(&w.credentials, &w.tenants),
            None,
            None,
        )
        .unwrap();
    assert!(after.lifecycle(T).is_none());
    let raw = String::from_utf8(w.memory.raw(CONTROL).unwrap()).unwrap();
    assert!(!raw.contains("lifecycle"));
}

#[test]
fn old_consumers_refuse_snapshots_with_lifecycle_state() {
    // The field set of a pre-lifecycle control-state consumer (strict).
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Legacy {
        schema: String,
        generation: u64,
        written_unix_ms: u64,
        tenants: Value,
        credentials: Value,
        #[serde(default)]
        directory: Value,
        #[serde(default)]
        migrations: Value,
    }
    let w = world();
    assert!(serde_json::from_slice::<Legacy>(&w.memory.raw(CONTROL).unwrap()).is_ok());
    reserve(&w.ops, &w.objects, &w.intent_for_t(KEY), NOW).unwrap();
    assert!(serde_json::from_slice::<Legacy>(&w.memory.raw(CONTROL).unwrap()).is_err());
}

#[test]
fn reservation_serializes_operations_per_tenant() {
    let w = world();
    let first = w.intent_for_t(KEY);
    let second = w.intent_for_t("another-key");
    reserve(&w.ops, &w.objects, &first, NOW).unwrap();
    // Idempotent for the holder: no new generation.
    let generation = w.snapshot().generation();
    reserve(&w.ops, &w.objects, &first, NOW).unwrap();
    assert_eq!(w.snapshot().generation(), generation);
    assert_eq!(
        reserve(&w.ops, &w.objects, &second, NOW).unwrap_err().code,
        "lifecycle_reserved"
    );
    // An unrelated tenant's change advances `A` and keeps the slot.
    w.objects
        .apply(NOW, &Edit::Suspend(OTHER.into(), true), None, None)
        .unwrap();
    let entry = w.snapshot().lifecycle(T).cloned().unwrap();
    assert!(
        matches!(entry.slot, Slot::Reserved { ref operation_id, .. } if *operation_id == first.operation_id)
    );
    assert_eq!(entry.generation, 1);
    // A non-create needs a routed tenant; a create needs an unrouted one.
    let mut routed_create = w.intent_for_t("routed");
    routed_create.tenant_id = OTHER.into();
    assert_eq!(
        reserve(&w.ops, &w.objects, &routed_create, NOW)
            .unwrap_err()
            .code,
        "lifecycle_transition_unavailable"
    );
}

#[test]
fn activation_publishes_route_and_receipt_atomically_and_keeps_restrictions() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    assert!(
        w.snapshot().record_for(T).is_none(),
        "a reservation is not routable"
    );
    w.objects
        .apply(NOW, &Edit::Revoke("aaaaaaaaaaaa".into()), None, None)
        .unwrap();
    w.objects
        .apply(NOW, &Edit::Suspend(T.into(), true), None, None)
        .unwrap();
    let route = writer_route(T);
    let receipt = activate(&w.ops, &w.objects, &intent, &route, &sha(b"proof"), NOW).unwrap();
    let snapshot = w.snapshot();
    assert_eq!(snapshot.record_for(T), Some(&route));
    assert_eq!(receipt.generation, snapshot.generation());
    assert_eq!(receipt.route_digest, control_state::route_digest(&route));
    assert_eq!(receipt.epoch, 1);
    assert_eq!(snapshot.admit(T).unwrap_err().code, "tenant_suspended");
    assert!(snapshot.authenticate(&w.tokens[0], NOW).is_err());
    assert!(snapshot.authenticate(&w.tokens[1], NOW).is_ok());
}

#[test]
fn activation_refuses_unsafe_routes() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    let mut authority_off = writer_route(T);
    authority_off.epoch = None;
    authority_off.authority_mode = Some(control_state::AuthorityMode::Off);
    let with_reader = Route::dedicated_for_test(T, 1);
    let shared = Route::shared_for_test(T);
    for route in [authority_off, with_reader, shared, writer_route(OTHER)] {
        assert!(activate(&w.ops, &w.objects, &intent, &route, &sha(b"p"), NOW).is_err());
    }
    assert!(
        activate(
            &w.ops,
            &w.objects,
            &intent,
            &writer_route(T),
            "not-hex",
            NOW
        )
        .is_err()
    );
    assert!(w.snapshot().record_for(T).is_none());
    // Only the reserved operation can activate.
    let stranger = w.intent_for_t("stranger");
    assert_eq!(
        activate(
            &w.ops,
            &w.objects,
            &stranger,
            &writer_route(T),
            &sha(b"p"),
            NOW
        )
        .unwrap_err()
        .code,
        "lifecycle_not_reserved"
    );
}

#[test]
fn lost_activation_acknowledgement_is_recovered_at_a_later_generation() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
    let receipt = activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    // Unrelated later generations, including a stale-directory reimport.
    w.objects
        .apply(NOW, &Edit::Suspend(OTHER.into(), true), None, None)
        .unwrap();
    w.objects
        .apply(NOW, &Edit::Reimport(&w.credentials, &w.tenants), None, None)
        .unwrap();
    let snapshot = w.snapshot();
    assert!(snapshot.generation() > receipt.generation);
    let entry = snapshot.lifecycle(T).unwrap();
    assert!(matches!(&entry.slot, Slot::Reserved { receipt: Some(r), .. } if *r == receipt));
    // A retry of the same activation reads back the same receipt.
    let generation = snapshot.generation();
    assert_eq!(
        activate(
            &w.ops,
            &w.objects,
            &intent,
            &writer_route(T),
            &sha(b"p"),
            NOW
        )
        .unwrap(),
        receipt
    );
    assert_eq!(w.snapshot().generation(), generation);
}

#[test]
fn directory_replacement_cannot_silently_drop_an_activated_route() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    let error = w
        .objects
        .apply(
            NOW,
            &Edit::Directory,
            Some(&[Route::shared_for_test(OTHER)]),
            None,
        )
        .err()
        .unwrap();
    // ITEM-007: the reservation guard refuses before snapshot validation.
    assert_eq!(error.code, "lifecycle_reserved");
    assert!(w.snapshot().record_for(T).is_some());
}

#[test]
fn terminal_receipt_is_sealed_before_the_slot_is_released_and_reused() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    // Not terminal yet: nothing is sealed or released.
    assert_eq!(
        w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
        "operation_not_terminal"
    );
    assert!(w.ops.terminal(&intent.operation_id).unwrap().is_none());
    let receipt = activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
    let terminal = w.ops.terminal(&intent.operation_id).unwrap().unwrap();
    assert_eq!(terminal.outcome, TerminalOutcome::Succeeded { receipt });
    match &w.snapshot().lifecycle(T).unwrap().slot {
        Slot::Released {
            operation_id,
            terminal_digest,
        } => {
            assert_eq!(*operation_id, intent.operation_id);
            assert_eq!(terminal_digest, sealed.digest());
        }
        other => panic!("{other:?}"),
    }
    // The route stays after the operation ends; a successor may reserve.
    assert!(w.snapshot().record_for(T).is_some());
    let successor = w
        .ops
        .accept(
            ADMIN,
            "successor",
            &Payload::SetReaders {
                tenant_id: T.into(),
                fleet: Fleet::Absent {},
            },
            &[],
            NOW,
        )
        .unwrap()
        .intent;
    reserve(&w.ops, &w.objects, &successor, NOW).unwrap();
    assert_eq!(w.snapshot().lifecycle(T).unwrap().generation, 2);
    // The prior outcome survives slot reuse in immutable history.
    assert!(w.ops.terminal(&intent.operation_id).unwrap().is_some());
}

#[test]
fn lost_terminal_acknowledgements_are_recovered_by_readback() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    w.memory.fault(Op::Put, "terminal.json", Fault::After, 0, 1);
    w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
    let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
    assert!(matches!(&w.snapshot().lifecycle(T).unwrap().slot,
        Slot::Released { terminal_digest, .. } if terminal_digest == sealed.digest()));
    // Idempotent afterwards.
    assert_eq!(
        w.ops.release(&w.objects, &intent, NOW).unwrap().digest(),
        sealed.digest()
    );
}

#[test]
fn unsealed_terminal_never_releases_the_slot() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.memory
        .fault(Op::Put, "terminal.json", Fault::Before, 0, 1);
    assert_eq!(
        w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
        "operation_indeterminate"
    );
    assert!(matches!(
        w.snapshot().lifecycle(T).unwrap().slot,
        Slot::Reserved { .. }
    ));
    w.ops.release(&w.objects, &intent, NOW).unwrap();
    assert_eq!(
        w.ops
            .terminal(&intent.operation_id)
            .unwrap()
            .unwrap()
            .outcome,
        TerminalOutcome::Cancelled
    );
    assert!(w.snapshot().record_for(T).is_none());
}

#[test]
fn lifecycle_entry_is_compact_and_strict() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    let raw: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
    // Largest form (reserved + receipt); 1024 tenants stay well below the
    // existing 1 MiB snapshot bound.
    let entry = &raw["lifecycle"][0];
    assert!(serde_json::to_vec(entry).unwrap().len() <= 640, "{entry}");
    let parse = |raw: &Value| {
        w.memory.set_raw(CONTROL, &serde_json::to_vec(raw).unwrap());
        w.objects.read().map(drop)
    };
    assert!(parse(&raw).is_ok());
    for (pointer, value) in [
        ("/lifecycle/0/extra", json!(1)),
        ("/lifecycle/0/slot/extra", json!(1)),
        ("/lifecycle/0/slot/receipt/extra", json!(1)),
        ("/lifecycle/0/slot/operation_id", json!("x".repeat(4096))),
        (
            "/lifecycle/0/slot/receipt/route_digest",
            json!(sha(b"other")),
        ),
        ("/lifecycle/0/slot/receipt/epoch", json!(9)),
        ("/lifecycle/0/slot/cancellation_requested", json!(true)),
        ("/lifecycle/0/generation", json!(0)),
    ] {
        let mut bad = raw.clone();
        let (parent, field) = pointer.rsplit_once('/').unwrap();
        bad.pointer_mut(parent).unwrap()[field] = value;
        assert!(parse(&bad).is_err(), "{pointer}");
    }
    let mut duplicate = raw.clone();
    let copy = duplicate["lifecycle"][0].clone();
    duplicate["lifecycle"].as_array_mut().unwrap().push(copy);
    assert!(parse(&duplicate).is_err());
}

#[test]
fn legacy_migration_and_lifecycle_reservation_exclude_each_other() {
    use crate::server::control_state::{AuthorityMode, Kind as RouteKind, Migration, Phase};
    use crate::server::tenant_migration;
    let w = world();
    // A legacy migration holds the shared-routed OTHER.
    let source = Route::shared_for_test(OTHER);
    let target = Route {
        kind: RouteKind::Dedicated,
        authority_mode: Some(AuthorityMode::Off),
        lineage: source.lineage + 1,
        ..source.clone()
    };
    let migration = Migration {
        id: "move-one".into(),
        tenant: OTHER.into(),
        phase: Phase::Prepared,
        source: source.clone(),
        target,
        source_lineage: source.lineage,
        target_lineage: source.lineage + 1,
        updated_unix_ms: NOW,
    };
    let generation = w.snapshot().generation();
    tenant_migration::prepare(&w.objects, "move-one", generation, &migration, NOW).unwrap();
    let mut held_by_migration = w.intent_for_t(KEY);
    held_by_migration.tenant_id = OTHER.into();
    assert_eq!(
        reserve(&w.ops, &w.objects, &held_by_migration, NOW)
            .unwrap_err()
            .code,
        "lifecycle_reserved"
    );
    // A lifecycle reservation on T blocks a legacy migration of T. A control
    // edit cannot route T while a create reservation holds it (ITEM-007),
    // so T is routed first and then held by a reader update.
    w.objects
        .apply(
            NOW,
            &Edit::Directory,
            Some(&[Route::shared_for_test(OTHER), Route::shared_for_test(T)]),
            None,
        )
        .unwrap();
    w.objects
        .update(NOW, |current| {
            current.reserve(T, &"3".repeat(32), Kind::SetReaders, &"4".repeat(64))
        })
        .unwrap();
    let mut blocked = migration.clone();
    blocked.id = "move-two".into();
    blocked.tenant = T.into();
    blocked.source = Route::shared_for_test(T);
    blocked.target.tenant = T.into();
    let generation = w.snapshot().generation();
    assert_eq!(
        tenant_migration::prepare(&w.objects, "move-two", generation, &blocked, NOW)
            .err()
            .unwrap()
            .code,
        "tenant_migration_conflict"
    );
}

// ------------------------------------------------------------- ITEM-003

#[test]
fn cancel_wins_the_cas_race_and_activation_cannot_follow() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    let racer = Objects::new(w.memory.clone(), CONTROL);
    let racer_ops = Operations::new(w.memory.clone(), PREFIX);
    let cancelling = intent.clone();
    w.memory.hook(Op::Put, CONTROL, move || {
        request_cancel(&racer_ops, &racer, &cancelling, NOW).unwrap();
    });
    let error = activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap_err();
    assert_eq!(error.code, "operation_cancelled");
    let snapshot = w.snapshot();
    assert!(snapshot.record_for(T).is_none());
    assert!(matches!(
        snapshot.lifecycle(T).unwrap().slot,
        Slot::Reserved {
            cancellation_requested: true,
            receipt: None,
            ..
        }
    ));
}

#[test]
fn activation_wins_the_cas_race_and_cancel_requires_retirement() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    let racer = Objects::new(w.memory.clone(), CONTROL);
    let racer_ops = Operations::new(w.memory.clone(), PREFIX);
    let activating = intent.clone();
    w.memory.hook(Op::Put, CONTROL, move || {
        activate(
            &racer_ops,
            &racer,
            &activating,
            &writer_route(T),
            &sha(b"p"),
            NOW,
        )
        .unwrap();
    });
    let error = request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, "retirement_required");
    let snapshot = w.snapshot();
    assert!(snapshot.record_for(T).is_some());
    assert!(matches!(
        snapshot.lifecycle(T).unwrap().slot,
        Slot::Reserved {
            cancellation_requested: false,
            receipt: Some(_),
            ..
        }
    ));
}

#[test]
fn indeterminate_cancel_is_reconciled_and_still_excludes_activation() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
    request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
    assert_eq!(
        activate(
            &w.ops,
            &w.objects,
            &intent,
            &writer_route(T),
            &sha(b"p"),
            NOW
        )
        .unwrap_err()
        .code,
        "operation_cancelled"
    );
}

fn action(operation: &str, destructive: bool) -> Action {
    Action {
        resource: APP.into(),
        operation: operation.into(),
        request_digest: sha(operation.as_bytes()),
        destructive,
    }
}

fn accepted_id(w: &World) -> String {
    w.accept(KEY, &create_payload("c"))
        .unwrap()
        .intent
        .operation_id
}

#[test]
fn step_is_persisted_before_dispatch_and_uncertain_until_settled() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    let create = action("create_app", false);
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap(),
        Decision::Dispatch(1)
    );
    let journal = w.ops.journal(&id).unwrap();
    assert_eq!(journal.steps[0].outcome, StepOutcome::Uncertain {});
    // Re-recording the same action after a crash means "read back the exact
    // resource", never a second dispatch.
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap(),
        Decision::Reconcile(1)
    );
    // A different action while the outcome is unknown is refused.
    let other = action("update_app", false);
    assert_eq!(
        w.ops.record(&id, "worker-a", &other).unwrap_err().code,
        "prior_action_unknown"
    );
    w.ops.settle(&id, "worker-a", 1, "revision-0001").unwrap();
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap(),
        Decision::Settled(1)
    );
    assert_eq!(
        w.ops.record(&id, "worker-a", &other).unwrap(),
        Decision::Dispatch(2)
    );
}

#[test]
fn a_bound_name_admits_exactly_one_create_request_per_operation() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    let create = |digest: &[u8]| Action {
        resource: APP.into(),
        operation: aca::CREATE_APP.into(),
        request_digest: sha(digest),
        destructive: false,
    };
    assert_eq!(
        w.ops
            .record(&id, "worker-a", &create(b"profile-1"))
            .unwrap(),
        Decision::Dispatch(1)
    );
    w.ops.settle(&id, "worker-a", 1, "created").unwrap();
    // A stale or changed profile must never PUT the spent name again, even
    // after the first create settled or the app was deleted.
    assert_eq!(
        w.ops
            .record(&id, "worker-a", &create(b"profile-2"))
            .unwrap_err()
            .code,
        "create_name_spent"
    );
    let delete = Action {
        resource: APP.into(),
        operation: "delete-app".into(),
        request_digest: sha(b"delete"),
        destructive: true,
    };
    assert_eq!(
        w.ops.record(&id, "worker-a", &delete).unwrap(),
        Decision::Dispatch(2)
    );
    w.ops.settle(&id, "worker-a", 2, "deleted").unwrap();
    for operation in [aca::CREATE_APP, aca::CREATE] {
        let again = Action {
            operation: operation.into(),
            ..create(b"profile-3")
        };
        assert_eq!(
            w.ops.record(&id, "worker-a", &again).unwrap_err().code,
            "create_name_spent"
        );
    }
    // The identical settled create is still only Settled, never re-sent.
    assert_eq!(
        w.ops
            .record(&id, "worker-a", &create(b"profile-1"))
            .unwrap(),
        Decision::Settled(1)
    );
    // Another resource is unaffected.
    let sibling = Action {
        resource: format!("{APP}-reader"),
        ..create(b"profile-1")
    };
    assert_eq!(
        w.ops.record(&id, "worker-a", &sibling).unwrap(),
        Decision::Dispatch(3)
    );
}

#[test]
fn racing_actuators_get_exactly_one_dispatch_and_a_superseded_fence_is_stale() {
    let w = world();
    let id = accepted_id(&w);
    let fence = w.ops.claim(&id, "worker-a", None).unwrap();
    let create = Action {
        resource: APP.into(),
        operation: aca::CREATE_APP.into(),
        request_digest: sha(b"profile-1"),
        destructive: false,
    };
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| w.ops.record_fenced(&id, &fence, &create)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let dispatched = results
        .iter()
        .filter(|r| matches!(r, Ok(Decision::Dispatch(_))))
        .count();
    assert_eq!(dispatched, 1, "{results:?}");
    assert!(results.iter().all(|r| {
        matches!(r, Ok(Decision::Dispatch(1) | Decision::Reconcile(1)))
            || r.as_ref()
                .is_err_and(|e| e.code == "operation_journal_conflict")
    }));
    // A crashed dispatch is never re-sent by a fresh attempt of the same
    // worker: it cannot claim without a stopped-actuator proof.
    assert_eq!(
        w.ops.claim(&id, "worker-a-restart", None).unwrap_err().code,
        "actuator_fence_unproven"
    );
    let stopped = ActuatorStopped::proven_for_test("worker-a", fence.epoch);
    let successor = w.ops.claim(&id, "worker-b", Some(&stopped)).unwrap();
    assert_eq!(
        w.ops.record_fenced(&id, &fence, &create).unwrap_err().code,
        "actuator_fence_stale"
    );
    // The successor only reconciles the unknown create.
    assert_eq!(
        w.ops.record_fenced(&id, &successor, &create).unwrap(),
        Decision::Reconcile(1)
    );
}

#[test]
fn ambiguous_step_write_is_reconciled_not_redispatched() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    let create = action("create_app", false);
    w.memory.fault(Op::Put, "journal.json", Fault::After, 0, 1);
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap_err().code,
        "operation_indeterminate"
    );
    // The step may exist; the retry finds it and must not dispatch again.
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap(),
        Decision::Reconcile(1)
    );
}

#[test]
fn settled_steps_are_immutable() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    w.ops
        .record(&id, "worker-a", &action("create_app", false))
        .unwrap();
    w.ops.settle(&id, "worker-a", 1, "revision-0001").unwrap();
    w.ops.settle(&id, "worker-a", 1, "revision-0001").unwrap();
    assert_eq!(
        w.ops
            .settle(&id, "worker-a", 1, "revision-0002")
            .unwrap_err()
            .code,
        "operation_step_conflict"
    );
    assert_eq!(
        w.ops.settle(&id, "worker-a", 9, "x").unwrap_err().code,
        "operation_step_conflict"
    );
}

#[test]
fn blob_journal_ownership_alone_cannot_take_over_an_actuator() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    let create = action("create_app", false);
    w.ops.record(&id, "worker-a", &create).unwrap();
    // worker-b can read and CAS the journal, but cannot prove worker-a will
    // not still dispatch its in-flight call.
    assert_eq!(
        w.ops.claim(&id, "worker-b", None).unwrap_err().code,
        "actuator_fence_unproven"
    );
    for wrong in [
        ActuatorStopped::proven_for_test("worker-z", 1),
        ActuatorStopped::proven_for_test("worker-a", 0),
        ActuatorStopped::proven_for_test("worker-a", 2),
    ] {
        assert_eq!(
            w.ops.claim(&id, "worker-b", Some(&wrong)).unwrap_err().code,
            "actuator_fence_unproven"
        );
    }
    let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
    w.ops.claim(&id, "worker-b", Some(&stopped)).unwrap();
    // The unknown prior action still blocks conflicting and destructive work.
    for blocked in [action("update_app", false), action("delete_app", true)] {
        assert_eq!(
            w.ops.record(&id, "worker-b", &blocked).unwrap_err().code,
            "prior_action_unknown"
        );
    }
    assert_eq!(
        w.ops.record(&id, "worker-b", &create).unwrap(),
        Decision::Reconcile(1)
    );
    // The paused former owner is fenced out of the journal.
    assert_eq!(
        w.ops.record(&id, "worker-a", &create).unwrap_err().code,
        "actuator_not_owner"
    );
    assert_eq!(
        w.ops.settle(&id, "worker-a", 1, "rev").unwrap_err().code,
        "actuator_not_owner"
    );
    w.ops.settle(&id, "worker-b", 1, "revision-0001").unwrap();
    assert_eq!(
        w.ops
            .record(&id, "worker-b", &action("delete_app", true))
            .unwrap(),
        Decision::Dispatch(2)
    );
}

fn fence(attempt: &str, epoch: u64) -> Fence {
    Fence {
        attempt: attempt.to_owned(),
        epoch,
    }
}

#[test]
fn the_first_claim_holds_fence_generation_one_and_persists_it() {
    let w = world();
    let id = accepted_id(&w);
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap(),
        fence("worker-a", 1)
    );
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let before = w.memory.raw(&name).unwrap();
    // Re-claiming by the owner keeps its generation and writes nothing.
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap(),
        fence("worker-a", 1)
    );
    assert_eq!(w.memory.raw(&name).unwrap(), before);
    let raw: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(raw["fence"], json!(1));
}

#[test]
fn a_superseded_fence_generation_cannot_mutate_the_journal() {
    let w = world();
    let id = accepted_id(&w);
    let old = w.ops.claim(&id, "worker-a", None).unwrap();
    let create = action("create_app", false);
    assert_eq!(
        w.ops.record_fenced(&id, &old, &create).unwrap(),
        Decision::Dispatch(1)
    );
    let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
    let new = w.ops.claim(&id, "worker-b", Some(&stopped)).unwrap();
    assert_eq!(new, fence("worker-b", 2));
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let taken = w.memory.raw(&name).unwrap();
    // Neither the old owner's identity nor its unexpired token matters: the
    // store's generation check refuses each of its mutations.
    for stale in [old.clone(), fence("worker-b", 1), fence("worker-b", 3)] {
        assert_eq!(
            w.ops.record_fenced(&id, &stale, &create).unwrap_err().code,
            "actuator_fence_stale"
        );
        assert_eq!(
            w.ops
                .observe_fenced(&id, &stale, 1, "arm-op-late")
                .unwrap_err()
                .code,
            "actuator_fence_stale"
        );
        assert_eq!(
            w.ops
                .settle_fenced(&id, &stale, 1, "revision-late")
                .unwrap_err()
                .code,
            "actuator_fence_stale"
        );
    }
    assert_eq!(w.memory.raw(&name).unwrap(), taken);
    // The current generation alone does not admit another identity.
    assert_eq!(
        w.ops
            .record_fenced(&id, &fence("worker-a", 2), &create)
            .unwrap_err()
            .code,
        "actuator_not_owner"
    );
    assert_eq!(
        w.ops.record_fenced(&id, &new, &create).unwrap(),
        Decision::Reconcile(1)
    );
    w.ops.observe_fenced(&id, &new, 1, "arm-op-1").unwrap();
    w.ops.settle_fenced(&id, &new, 1, "revision-0001").unwrap();
}

#[test]
fn a_returning_owner_cannot_reuse_its_superseded_fence() {
    let w = world();
    let id = accepted_id(&w);
    let first = w.ops.claim(&id, "worker-a", None).unwrap();
    let b = w
        .ops
        .claim(
            &id,
            "worker-b",
            Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
        )
        .unwrap();
    let again = w
        .ops
        .claim(
            &id,
            "worker-a",
            Some(&ActuatorStopped::proven_for_test("worker-b", 2)),
        )
        .unwrap();
    assert_eq!((b.epoch, again.epoch), (2, 3));
    // worker-a owns the journal again, but its first generation is stale.
    assert_eq!(
        w.ops
            .record_fenced(&id, &first, &action("create_app", false))
            .unwrap_err()
            .code,
        "actuator_fence_stale"
    );
    assert_eq!(
        w.ops
            .record_fenced(&id, &again, &action("create_app", false))
            .unwrap(),
        Decision::Dispatch(1)
    );
}

#[test]
fn platform_signals_and_elapsed_time_are_never_a_fence() {
    use std::time::Duration;
    let w = world();
    let id = accepted_id(&w);
    let owner = w.ops.claim(&id, "worker-a", None).unwrap();
    // Live ACA A/B evidence: a write admitted ~31 s after stop, a token
    // valid 845 s+ after its identity was deleted, RBAC revocation
    // non-monotonic over 304-444 s. None of it, alone or together, fences.
    let all = [
        NonFenceEvidence::StoppedStatus,
        NonFenceEvidence::ExecutionDeleted,
        NonFenceEvidence::PodDeleted,
        NonFenceEvidence::IdentityDeleted,
        NonFenceEvidence::RoleDeleted,
        NonFenceEvidence::Elapsed(Duration::from_secs(31)),
        NonFenceEvidence::Elapsed(Duration::from_secs(845)),
        NonFenceEvidence::Elapsed(Duration::from_secs(444)),
        NonFenceEvidence::Elapsed(Duration::MAX),
    ];
    let mut sets: Vec<&[NonFenceEvidence]> = all.iter().map(std::slice::from_ref).collect();
    sets.push(&all);
    sets.push(&[]);
    for evidence in sets {
        let refused = ActuatorStopped::from_evidence(&owner, evidence);
        assert_eq!(
            refused.err().unwrap().code,
            "actuator_fence_unproven",
            "{evidence:?}"
        );
    }
    assert_eq!(
        w.ops.claim(&id, "worker-b", None).unwrap_err().code,
        "actuator_fence_unproven"
    );
    assert_eq!(w.ops.journal(&id).unwrap().fence, 1);
}

#[test]
fn a_journal_written_before_the_fence_reads_as_generation_zero() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let mut legacy: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("fence");
    w.memory
        .set_raw(&name, &serde_json::to_vec(&legacy).unwrap());
    // A journal from before the fence also predates its high-water mark.
    w.memory
        .remove(&format!("{PREFIX}/operations/{id}/fence.json"));
    assert_eq!(w.ops.journal(&id).unwrap().fence, 0);
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap(),
        fence("worker-a", 0)
    );
    assert_eq!(
        w.ops
            .claim(
                &id,
                "worker-b",
                Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
            )
            .unwrap_err()
            .code,
        "actuator_fence_unproven"
    );
    assert_eq!(
        w.ops
            .claim(
                &id,
                "worker-b",
                Some(&ActuatorStopped::proven_for_test("worker-a", 0)),
            )
            .unwrap(),
        fence("worker-b", 1)
    );
    assert_eq!(
        w.ops
            .record_fenced(&id, &fence("worker-a", 0), &action("create_app", false))
            .unwrap_err()
            .code,
        "actuator_fence_stale"
    );
}

/// Review R1: restoring older journal bytes under a fresh ETag must not
/// revive a superseded fence. The high-water generation lives outside the
/// journal, so a restored journal is refused to every caller.
#[test]
fn a_restored_journal_never_revives_a_superseded_fence() {
    let w = world();
    let id = accepted_id(&w);
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let first = w.ops.claim(&id, "worker-a", None).unwrap();
    let saved = w.memory.raw(&name).unwrap();
    w.ops
        .claim(
            &id,
            "worker-b",
            Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
        )
        .unwrap();
    let again = w
        .ops
        .claim(
            &id,
            "worker-a",
            Some(&ActuatorStopped::proven_for_test("worker-b", 2)),
        )
        .unwrap();
    assert_eq!(again.epoch, 3);
    w.memory.set_raw(&name, &saved);
    let create = action("create_app", false);
    let code = |result: Result<Decision, ApiError>| result.unwrap_err().code;
    assert_eq!(
        code(w.ops.record_fenced(&id, &first, &create)),
        "actuator_fence_stale"
    );
    assert_eq!(
        w.ops.holds(&id, &first).unwrap_err().code,
        "actuator_fence_stale"
    );
    assert_eq!(
        code(w.ops.record_fenced(&id, &again, &create)),
        "operation_journal_rolled_back"
    );
    assert_eq!(
        code(w.ops.record(&id, "worker-a", &create)),
        "operation_journal_rolled_back"
    );
    assert_eq!(
        w.ops.holds(&id, &again).unwrap_err().code,
        "operation_journal_rolled_back"
    );
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap_err().code,
        "operation_journal_rolled_back"
    );
    assert_eq!(
        w.ops
            .claim(
                &id,
                "worker-c",
                Some(&ActuatorStopped::proven_for_test("worker-a", 1)),
            )
            .unwrap_err()
            .code,
        "operation_journal_rolled_back"
    );
    assert_eq!(
        w.ops.journal(&id).unwrap_err().code,
        "operation_journal_rolled_back"
    );
    assert_eq!(w.memory.raw(&name).unwrap(), saved);
}

/// Review R1: the mark is raised after the journal write. If that write
/// fails the claim reports an error, and a retry by the same attempt
/// raises the mark without changing the journal again.
#[test]
fn a_claim_whose_mark_write_failed_is_repaired_by_its_retry() {
    let w = world();
    let id = accepted_id(&w);
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let mark = format!("{PREFIX}/operations/{id}/fence.json");
    w.memory.fault(Op::Put, "fence.json", Fault::Refuse, 0, 1);
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap_err().code,
        "operation_store_unavailable"
    );
    assert!(w.memory.raw(&mark).is_none());
    let written = w.memory.raw(&name).unwrap();
    assert_eq!(w.ops.claim(&id, "worker-a", None).unwrap().epoch, 1);
    assert_eq!(w.memory.raw(&name).unwrap(), written);
    let stored: serde_json::Value = serde_json::from_slice(&w.memory.raw(&mark).unwrap()).unwrap();
    assert_eq!(stored["fence"], 1);
}

/// Review R1, the read order: a claim writes the journal and then raises
/// the mark, so a read takes the mark first and the journal after it. A
/// claim that lands between a reader's two reads, before either one, is
/// then never taken for a restored journal: the reader sees the claim's
/// journal, and a competing claimant is refused as superseded
/// (`actuator_fence_unproven`). Read the other way round, a journal read
/// before the claim looked older than the mark raised after it, and both
/// were refused `operation_journal_rolled_back`.
#[test]
fn a_claim_between_a_readers_two_reads_is_never_a_rollback() {
    let mut seen = Vec::new();
    for between in ["fence.json", "journal.json"] {
        for reader in ["journal", "claim"] {
            let w = world();
            let id = accepted_id(&w);
            let racer = Operations::new(w.memory.clone(), PREFIX);
            let racing_id = id.clone();
            w.memory.hook(Op::Get, between, move || {
                racer.claim(&racing_id, "worker-b", None).unwrap();
            });
            let outcome = match reader {
                "journal" => w
                    .ops
                    .journal(&id)
                    .map(|journal| format!("{:?} at {}", journal.attempt, journal.fence)),
                _ => w
                    .ops
                    .claim(&id, "worker-a", None)
                    .map(|fence| format!("claimed at {}", fence.epoch)),
            };
            seen.push((
                format!("{reader}, the claim before its {between} read"),
                outcome.unwrap_or_else(|error| error.code.to_string()),
            ));
            assert_eq!(
                w.ops.journal(&id).unwrap().attempt.as_deref(),
                Some("worker-b")
            );
        }
    }
    let expected = |between: &str| {
        [
            (
                format!("journal, the claim before its {between} read"),
                "Some(\"worker-b\") at 1".to_owned(),
            ),
            (
                format!("claim, the claim before its {between} read"),
                "actuator_fence_unproven".to_owned(),
            ),
        ]
    };
    assert_eq!(
        seen,
        [expected("fence.json"), expected("journal.json")].concat()
    );
}

#[test]
fn concurrent_first_claims_have_one_owner() {
    let w = world();
    let id = accepted_id(&w);
    let racer = Operations::new(w.memory.clone(), PREFIX);
    let racing_id = id.clone();
    w.memory.hook(Op::Put, "journal.json", move || {
        racer.claim(&racing_id, "worker-b", None).unwrap();
    });
    assert_eq!(
        w.ops.claim(&id, "worker-a", None).unwrap_err().code,
        "actuator_fence_unproven"
    );
    assert_eq!(
        w.ops.journal(&id).unwrap().attempt.as_deref(),
        Some("worker-b")
    );
}

#[test]
fn unresolved_side_effect_blocks_terminal_release() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.ops.claim(&intent.operation_id, "worker-a", None).unwrap();
    w.ops
        .record(
            &intent.operation_id,
            "worker-a",
            &action("create_app", false),
        )
        .unwrap();
    request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
    assert_eq!(
        w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
        "cleanup_pending"
    );
    assert!(w.ops.terminal(&intent.operation_id).unwrap().is_none());
    assert!(matches!(
        w.snapshot().lifecycle(T).unwrap().slot,
        Slot::Reserved { .. }
    ));
    w.ops
        .settle(&intent.operation_id, "worker-a", 1, "absent")
        .unwrap();
    w.ops.release(&w.objects, &intent, NOW).unwrap();
}

#[test]
fn an_ended_operation_can_never_reserve_or_activate_again() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.ops.release(&w.objects, &intent, NOW).unwrap();
    // Recovery from the operation ID alone must not re-open the slot.
    assert_eq!(
        reserve(&w.ops, &w.objects, &intent, NOW).unwrap_err().code,
        "operation_terminal"
    );
    assert_eq!(
        activate(
            &w.ops,
            &w.objects,
            &intent,
            &writer_route(T),
            &sha(b"p"),
            NOW
        )
        .unwrap_err()
        .code,
        "operation_terminal"
    );
    // The snapshot refuses it too, independent of the terminal record.
    let error = w
        .snapshot()
        .reserve(
            T,
            &intent.operation_id,
            intent.kind(),
            &intent.request_digest,
        )
        .err()
        .unwrap();
    assert_eq!(error.code, "operation_terminal");
    assert!(w.snapshot().record_for(T).is_none());
}

#[test]
fn an_action_recorded_while_sealing_blocks_the_seal() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    w.ops.claim(&intent.operation_id, "worker-a", None).unwrap();
    request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
    // The live owner records a step just before the sealing journal CAS.
    let racer = Operations::new(w.memory.clone(), PREFIX);
    let id = intent.operation_id.clone();
    w.memory.hook(Op::Put, "journal.json", move || {
        assert_eq!(
            racer
                .record(&id, "worker-a", &action("create_app", false))
                .unwrap(),
            Decision::Dispatch(1)
        );
    });
    assert_eq!(
        w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
        "cleanup_pending"
    );
    assert!(w.ops.terminal(&intent.operation_id).unwrap().is_none());
    assert!(matches!(
        w.snapshot().lifecycle(T).unwrap().slot,
        Slot::Reserved { .. }
    ));
    // Once settled, sealing closes the journal: no later action is recorded.
    w.ops
        .settle(&intent.operation_id, "worker-a", 1, "absent")
        .unwrap();
    w.ops.release(&w.objects, &intent, NOW).unwrap();
    assert!(w.ops.journal(&intent.operation_id).unwrap().closed);
    assert_eq!(
        w.ops
            .record(
                &intent.operation_id,
                "worker-a",
                &action("delete_app", true)
            )
            .unwrap_err()
            .code,
        "operation_terminal"
    );
}

#[test]
fn journal_is_strict() {
    let w = world();
    let id = accepted_id(&w);
    w.ops.claim(&id, "worker-a", None).unwrap();
    w.ops
        .record(&id, "worker-a", &action("create_app", false))
        .unwrap();
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let good: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
    for pointer in [
        "/extra",
        "/steps/0/extra",
        "/steps/0/action/extra",
        "/steps/0/outcome/extra",
    ] {
        let mut bad = good.clone();
        let (parent, field) = pointer.rsplit_once('/').unwrap();
        bad.pointer_mut(parent).unwrap()[field] = json!(1);
        w.memory.set_raw(&name, &serde_json::to_vec(&bad).unwrap());
        assert_eq!(
            w.ops.journal(&id).unwrap_err().code,
            "operation_state_invalid",
            "{pointer}"
        );
    }
}

/// DD-009 slice E0 (ruling D1): an operation its transfer suffix owns (its
/// journal has a `suffix` state, which only the suffix's claim sets) is
/// owned by no generic caller. The generic claim refuses it to its owner,
/// to another attempt and to a proven takeover; `holds` and every generic
/// journal mutation, fenced or by attempt, refuse it; and so does the
/// generic seal, so no terminal is written and the slot stays reserved.
/// Nothing is written.
#[test]
fn dd009_e0_a_suffix_owned_journal_refuses_every_generic_path() {
    let w = world();
    let intent = w.intent_for_t(KEY);
    let id = intent.operation_id.clone();
    reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
    activate(
        &w.ops,
        &w.objects,
        &intent,
        &writer_route(T),
        &sha(b"p"),
        NOW,
    )
    .unwrap();
    let owner = w.ops.claim(&id, "worker-a", None).unwrap();
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let mut journal: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
    journal["suffix"] = json!({
        "schema": "vlite.tenant-deployment.transfer-suffix.v1",
        "phase_two_id": "a".repeat(32),
        "lifecycle_generation": 1,
        "transfer_receipt": "b".repeat(64),
    });
    w.memory
        .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
    let (bytes, control) = (w.memory.raw(&name).unwrap(), w.memory.raw(CONTROL).unwrap());
    let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
    let delete = action("delete_app", true);
    let refused: Vec<(&str, ApiError)> = vec![
        ("claim", w.ops.claim(&id, "worker-a", None).unwrap_err()),
        (
            "claim other",
            w.ops.claim(&id, "worker-b", None).unwrap_err(),
        ),
        (
            "claim proven",
            w.ops.claim(&id, "worker-b", Some(&stopped)).unwrap_err(),
        ),
        ("holds", w.ops.holds(&id, &owner).unwrap_err()),
        (
            "record_fenced",
            w.ops.record_fenced(&id, &owner, &delete).unwrap_err(),
        ),
        (
            "record",
            w.ops.record(&id, "worker-a", &delete).unwrap_err(),
        ),
        (
            "observe_fenced",
            w.ops
                .observe_fenced(&id, &owner, 1, "arm-op-1")
                .unwrap_err(),
        ),
        (
            "settle_fenced",
            w.ops.settle_fenced(&id, &owner, 1, "absent").unwrap_err(),
        ),
        (
            "settle",
            w.ops.settle(&id, "worker-a", 1, "absent").unwrap_err(),
        ),
        ("seal", w.ops.release(&w.objects, &intent, NOW).unwrap_err()),
    ];
    for (path, error) in refused {
        assert_eq!(error.code, "operation_suffix_only", "{path}");
    }
    assert_eq!(w.memory.raw(&name).unwrap(), bytes, "the journal changed");
    assert_eq!(w.memory.raw(CONTROL).unwrap(), control, "the slot moved");
    assert!(w.ops.terminal(&id).unwrap().is_none());
    assert!(matches!(
        w.snapshot().lifecycle(T).unwrap().slot,
        Slot::Reserved { .. }
    ));
}

/// DD-009 slice E0: a journal with no transfer suffix is written without
/// the field, so an operation with no suffix keeps its exact bytes (a
/// binary that predates the field refuses one that has it). The suffix
/// state itself is strict.
#[test]
fn dd009_e0_a_journal_without_a_suffix_keeps_its_bytes() {
    let w = world();
    let id = accepted_id(&w);
    let owner = w.ops.claim(&id, "worker-a", None).unwrap();
    w.ops
        .record_fenced(&id, &owner, &action("create_app", false))
        .unwrap();
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let written: Value = serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
    let mut keys: Vec<&str> = written
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "attempt",
            "closed",
            "fence",
            "generation",
            "operation_id",
            "schema",
            "steps"
        ]
    );
    let mut stray = written.clone();
    stray["suffix"] = json!({
        "schema": "vlite.tenant-deployment.transfer-suffix.v1",
        "phase_two_id": "a".repeat(32),
        "lifecycle_generation": 1,
        "transfer_receipt": "b".repeat(64),
        "extra": 1,
    });
    w.memory
        .set_raw(&name, &serde_json::to_vec(&stray).unwrap());
    assert_eq!(
        w.ops.journal(&id).unwrap_err().code,
        "operation_state_invalid"
    );
}

/// ITEM-008 assessment fixture on the real set protocol: a reader's
/// operation pin rewrites the whole set record, in the same coordination
/// store and prefix as the writer authority and the lifecycle guard. No
/// object-level grant can therefore allow the pin without also allowing
/// publication, deletion and verification rewrites, so reader fleets stay
/// denied. This proves the layout only, not Azure RBAC or mount enforcement.
#[test]
fn reader_pins_share_authority_scope_so_reader_fleets_stay_denied() {
    use crate::server::cloud_backup::PinKind;
    use std::collections::BTreeMap;
    let (env, authority, _claim) = crate::server::cloud_recovery::tests::setup_ha();
    guard::Guards::of(&authority).hold(T, OTHER).unwrap();
    let (_, prefix) = env.sets.coordination();
    let objects = || -> BTreeMap<String, Vec<u8>> {
        env.meta
            .names()
            .into_iter()
            .filter_map(|name| env.meta.raw(&name).map(|bytes| (name, bytes)))
            .collect()
    };
    let before = objects();
    let record = format!("{prefix}sets/{}/record.json", env.set_id);
    for control in [
        format!("{prefix}authority.json"),
        format!("{prefix}{}", guard::OBJECT),
        record.clone(),
    ] {
        assert!(before.contains_key(&control), "{control} shares the store");
    }
    env.sets
        .pin(
            &env.set_id,
            "reader-apply:replica-1",
            PinKind::Operation,
            NOW,
        )
        .unwrap();
    let after = objects();
    let changed: Vec<_> = after
        .iter()
        .filter(|(name, bytes)| before.get(*name) != Some(*bytes))
        .map(|(name, _)| name.clone())
        .collect();
    assert_eq!(changed, [record.as_str()], "a pin writes only the record");
    // The one object a pin needs also carries the set's lifecycle state.
    let written: Value = serde_json::from_slice(&after[&record]).unwrap();
    for field in ["state", "manifest_sha256", "pins", "delete_reason"] {
        assert!(written.get(field).is_some(), "{field}");
    }
    assert_eq!(written["pins"].as_array().unwrap().len(), 1);
    let refusal = pin_scope_unproven();
    assert_eq!(refusal.status, axum::http::StatusCode::CONFLICT);
    assert_eq!(refusal.code, "pin_scope_unproven");
}

// ------------------------------------------------------------- EPIC-004

mod epic_004 {
    //! design-tenant-provisioning EPIC-004 (ITEM-009..011) over a scripted
    //! in-memory ARM port. Nothing is dispatched to any cloud.
    use super::*;
    use crate::server::authority::{AuthorityStore, HeadRef};
    use aca::{
        Arm, ArmError, BudgetApproval, Call, Demand, Desired, Driver, Observed, Ownership, Poll,
        Preflighted, Profile, Qualification, QuotaProof, Revision, Revisions, Verb,
    };
    use std::collections::VecDeque;
    use std::sync::Mutex;

    const ENV: &str =
        "/subscriptions/s/resourceGroups/g/providers/Microsoft.App/managedEnvironments/e";
    const STORE: &str =
        "/subscriptions/s/resourceGroups/g/providers/Microsoft.Storage/storageAccounts/s";
    const APP1: &str = "/subscriptions/s/resourceGroups/g/providers/Microsoft.App/containerApps/w1";
    const TARGET: &str = "target/";
    const LINEAGE: u64 = 0x77;

    fn ours(tenant: &str) -> String {
        format!("{}:{tenant}", aca::OWNER_TAG)
    }

    #[cfg(test)]
    mod operation_listing_pagination {
        use super::*;
        use crate::server::cloud_backup::{Blob, Cond, ObjectPage, ObjectStore, StoreError};
        use std::io::Write;
        use std::path::Path;

        struct TwoObjectPages(Arc<Memory>);

        impl ObjectStore for TwoObjectPages {
            fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
                self.0.get(name, max)
            }

            fn download(
                &self,
                name: &str,
                out: &mut dyn Write,
                max: u64,
            ) -> Result<u64, StoreError> {
                self.0.download(name, out, max)
            }

            fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
                self.0.put(name, bytes, cond)
            }

            fn put_file(
                &self,
                name: &str,
                path: &Path,
                cond: Cond<'_>,
            ) -> Result<String, StoreError> {
                self.0.put_file(name, path, cond)
            }

            fn delete(&self, name: &str) -> Result<(), StoreError> {
                self.0.delete(name)
            }

            fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
                self.0.list(prefix)
            }

            fn list_page(
                &self,
                prefix: &str,
                marker: Option<&str>,
                _count: usize,
            ) -> Result<ObjectPage, StoreError> {
                let mut names = self.0.list(prefix)?;
                names.sort_unstable();
                let start = marker.map_or(0, |marker| {
                    names.partition_point(|name| name.as_str() <= marker)
                });
                let end = start.saturating_add(2).min(names.len());
                let next_marker = (end < names.len()).then(|| names[end - 1].clone());
                Ok(ObjectPage {
                    names: names[start..end].to_vec(),
                    next_marker,
                })
            }
        }

        #[test]
        fn operation_cursor_revisits_the_page_start_without_skipping_ids() {
            let memory = Arc::new(Memory::default());
            let ids = [1, 2, 3].map(|n| format!("{n:032x}"));
            for id in &ids {
                memory.set_raw(&format!("provisioning/operations/{id}/intent.json"), b"{}");
            }
            let operations = Operations::new(Arc::new(TwoObjectPages(memory)), "provisioning");

            let first = operations.ids(None, 2).unwrap();
            assert_eq!(first.ids, ids[..2]);
            let cursor = OperationCursor::parse(first.next_after.as_deref().unwrap()).unwrap();
            assert_eq!(
                cursor.marker.as_deref(),
                Some(format!("provisioning/operations/{}/intent.json", ids[1]).as_str())
            );
            assert_eq!(cursor.after, ids[1]);

            let second = operations.ids(Some(&cursor), 2).unwrap();
            assert_eq!(second.ids, ids[2..]);
            assert_eq!(second.next_after, None);
        }
    }

    fn app(owner: &str, config: &str, active: &[bool]) -> Observed {
        Observed {
            owner: Some(owner.into()),
            config_digest: config.into(),
            succeeded: true,
            revisions: Revisions::Complete(
                active
                    .iter()
                    .enumerate()
                    .map(|(i, active)| Revision {
                        name: format!("r{i}"),
                        active: *active,
                        config_digest: config.into(),
                    })
                    .collect(),
            ),
            mounts: false,
        }
    }

    fn plain(owner: Option<&str>, config: &str) -> Observed {
        Observed {
            owner: owner.map(str::to_owned),
            config_digest: config.into(),
            succeeded: true,
            revisions: Revisions::NotApplicable,
            mounts: false,
        }
    }

    enum Begin {
        /// Takes effect at once.
        Apply,
        /// Accepted; takes effect only when the test applies it.
        Pending(&'static str),
        /// Lost acknowledgement before any ID was returned.
        Unknown,
        Refused(&'static str),
        /// Refused with no effect, after `Observed` appeared at the name
        /// (another actor won the race since the pre-dispatch read).
        RefuseAfter(&'static str, Observed),
        /// Someone else's resource appears at the name.
        Collide(Observed),
        /// Takes effect at once, but its operation keeps running (it may
        /// still act afterwards).
        ApplyRunning(&'static str),
    }

    #[derive(Default)]
    struct MockArm {
        resources: Mutex<BTreeMap<String, Observed>>,
        reader_origin: Mutex<Option<String>>,
        calls: Mutex<Vec<Call>>,
        begins: Mutex<VecDeque<Begin>>,
        polls: Mutex<VecDeque<Result<Poll, ArmError>>>,
        polled: Mutex<Vec<String>>,
        read_fails: Mutex<bool>,
        on_read: Mutex<Option<ReadHook>>,
        on_begin: Mutex<Option<ReadHook>>,
        /// Models an adapter that cannot dispatch a new update (as
        /// `ArmClient`, with no proven conditional update).
        updates_unproven: Mutex<bool>,
        /// Models an adapter that cannot dispatch a new delete (as
        /// `ArmClient`, with no proven ownership fence).
        deletes_unproven: Mutex<bool>,
        /// Models an adapter that cannot dispatch a new stop (as
        /// `ArmClient`, with no proven ownership fence).
        stops_unproven: Mutex<bool>,
    }

    /// Runs once, just before the next resource readback (a deterministic
    /// interleaving point for another executor).
    type ReadHook = Box<dyn FnOnce() + Send>;

    /// The mock's key for `resource`: as ARM (and `ArmClient`) resolve IDs
    /// ASCII case-insensitively, an ID differing only in case addresses the
    /// resource already stored (under the case it was first stored in).
    /// Mock semantics only; this is no cloud qualification.
    fn stored_key(resources: &BTreeMap<String, Observed>, resource: &str) -> String {
        resources
            .keys()
            .find(|stored| stored.eq_ignore_ascii_case(resource))
            .cloned()
            .unwrap_or_else(|| resource.to_owned())
    }

    impl MockArm {
        fn on_read(&self, f: impl FnOnce() + Send + 'static) {
            *self.on_read.lock().unwrap() = Some(Box::new(f));
        }

        /// Runs once, when the next call is dispatched (before its effect).
        fn on_begin(&self, f: impl FnOnce() + Send + 'static) {
            *self.on_begin.lock().unwrap() = Some(Box::new(f));
        }

        fn effect(&self, call: &Call) {
            let mut resources = self.resources.lock().unwrap();
            let key = stored_key(&resources, &call.resource);
            match &call.verb {
                Verb::Put { config_digest } => {
                    let found = if call.resource.contains("/containerApps/") {
                        app(&call.owner, config_digest, &[true])
                    } else {
                        plain(Some(&call.owner), config_digest)
                    };
                    resources.insert(key, found);
                }
                // EPIC-005: an in-place update rolls a new active revision.
                Verb::Update { config_digest } => {
                    if let Some(found) = resources.get_mut(&key)
                        && let Revisions::Complete(revisions) = &mut found.revisions
                    {
                        revisions.iter_mut().for_each(|r| r.active = false);
                        revisions.push(Revision {
                            name: format!("r{}", revisions.len()),
                            active: true,
                            config_digest: config_digest.clone(),
                        });
                        found.config_digest = config_digest.clone();
                    }
                }
                Verb::Delete => {
                    resources.remove(&key);
                }
                Verb::Stop => {
                    if let Some(Observed {
                        revisions: Revisions::Complete(revisions),
                        ..
                    }) = resources.get_mut(&key)
                    {
                        revisions.iter_mut().for_each(|r| r.active = false);
                    }
                }
            }
        }

        fn put(&self, resource: &str, found: Observed) {
            let mut resources = self.resources.lock().unwrap();
            let key = stored_key(&resources, resource);
            resources.insert(key, found);
        }

        fn get(&self, resource: &str) -> Option<Observed> {
            let resources = self.resources.lock().unwrap();
            resources.get(&stored_key(&resources, resource)).cloned()
        }

        fn script(&self, begin: Begin) {
            self.begins.lock().unwrap().push_back(begin);
        }

        fn polls(&self, polls: impl IntoIterator<Item = Result<Poll, ArmError>>) {
            self.polls.lock().unwrap().extend(polls);
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        fn count(&self, verb: &Verb) -> usize {
            self.calls().iter().filter(|c| c.verb == *verb).count()
        }
    }

    impl Arm for MockArm {
        fn reader_origin(&self, id: &str, owner: &str) -> Option<String> {
            assert_eq!(self.get(id)?.owner.as_deref(), Some(owner));
            self.reader_origin.lock().unwrap().clone()
        }

        /// The offline fake models an adapter with a create primitive, so
        /// the driver's create paths stay exercised here.
        fn dispatches_new_creates(&self) -> bool {
            true
        }

        /// A new update unless a test models an adapter without one.
        fn dispatches_new_updates(&self) -> bool {
            !*self.updates_unproven.lock().unwrap()
        }

        /// A new delete unless a test models an adapter without one.
        fn dispatches_new_deletes(&self) -> bool {
            !*self.deletes_unproven.lock().unwrap()
        }

        /// A new stop unless a test models an adapter without one.
        fn dispatches_new_stops(&self) -> bool {
            !*self.stops_unproven.lock().unwrap()
        }

        fn begin(&self, call: &Call) -> Result<String, ArmError> {
            let hook = self.on_begin.lock().unwrap().take();
            if let Some(f) = hook {
                f();
            }
            let mut calls = self.calls.lock().unwrap();
            calls.push(call.clone());
            let id = format!("arm-op-{}", calls.len());
            drop(calls);
            let next = self.begins.lock().unwrap().pop_front();
            match next.unwrap_or(Begin::Apply) {
                Begin::Apply => {
                    self.effect(call);
                    Ok(id)
                }
                Begin::Pending(id) => Ok(id.into()),
                Begin::Unknown => Err(ArmError::Unknown),
                Begin::Refused(code) => Err(ArmError::Refused(code.into())),
                Begin::RefuseAfter(code, found) => {
                    self.put(&call.resource, found);
                    Err(ArmError::Refused(code.into()))
                }
                Begin::Collide(found) => {
                    self.put(&call.resource, found);
                    Ok(id)
                }
                Begin::ApplyRunning(id) => {
                    self.effect(call);
                    Ok(id.into())
                }
            }
        }

        fn poll(&self, operation: &str) -> Result<Poll, ArmError> {
            self.polled.lock().unwrap().push(operation.into());
            self.polls
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(Poll::Succeeded))
        }

        fn read(&self, resource: &str) -> Result<Option<Observed>, ArmError> {
            let hook = self.on_read.lock().unwrap().take();
            if let Some(f) = hook {
                f();
            }
            if *self.read_fails.lock().unwrap() {
                return Err(ArmError::Unknown);
            }
            Ok(self.get(resource))
        }
    }

    fn desired(resource: &str, app: bool, ownership: Ownership) -> Desired {
        Desired {
            resource: resource.into(),
            config_digest: sha(resource.as_bytes()),
            app,
            ownership,
        }
    }

    const PEAK: Demand = Demand {
        apps: 2,
        cores_milli: 2000,
        memory_mib: 4096,
    };

    fn ready(resources: Vec<Desired>) -> Preflighted {
        aca::preflight(
            Profile::for_test(resources, PEAK),
            Some(&Qualification::for_test()),
            Some(&QuotaProof::for_test(PEAK)),
            Some(&BudgetApproval::for_test()),
        )
        .unwrap()
    }

    /// ENV pre-exists (verified); STORE and APP1 are created.
    fn standard() -> Preflighted {
        ready(vec![
            desired(ENV, false, Ownership::Verified),
            desired(STORE, false, Ownership::Owned),
            desired(APP1, true, Ownership::Owned),
        ])
    }

    fn app_only() -> Preflighted {
        ready(vec![desired(APP1, true, Ownership::Owned)])
    }

    fn arm_with_env() -> MockArm {
        let arm = MockArm::default();
        arm.put(ENV, plain(None, &sha(ENV.as_bytes())));
        arm
    }

    fn reserved(w: &World) -> Intent {
        let intent = w.intent_for_t(KEY);
        reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
        intent
    }

    fn driver<'a>(w: &'a World, arm: &'a MockArm, intent: &'a Intent) -> Driver<'a> {
        Driver::new(&w.ops, arm, intent, "worker-a", None, 3).unwrap()
    }

    #[test]
    fn a_bound_seed_key_name_is_not_materialization_or_provenance_proof() {
        let w = world();
        let intent = reserved(&w);
        let reference = aca::seed_key_reference(&intent.operation_id).unwrap();
        let mut document: Value = serde_json::from_slice(PROFILE).unwrap();
        document["seed_configuration"] = json!({
            "dimensions":3, "encryption":{"mode":"secret_reference","secretRef":reference}
        });
        let container =
            &mut document["resources"][0]["body"]["properties"]["template"]["containers"][0];
        container["command"] = json!(["/usr/local/bin/vlite-server"]);
        container["args"] = json!([
            "/data/vectors.vlite",
            "--serve-mode",
            "writer",
            "--bind",
            "0.0.0.0:8080",
            "--allow-remote",
            "--gateway-trust-file",
            "/run/vlite/trust.json",
            "--durability",
            "full",
            "--authority-target-file",
            "/run/vlite/archive-target.json",
            "--archive-policy-file",
            "/run/vlite/archive-policy.json"
        ]);
        container["env"] = json!([{
            "name":"VLITE_ENCRYPTION_KEY_HEX", "secretRef":reference.split('@').next().unwrap()
        }]);
        let profile = aca::preflight(
            Profile::parse(&serde_json::to_vec(&document).unwrap()).unwrap(),
            Some(&Qualification::for_test()),
            Some(&QuotaProof::for_test(PEAK)),
            Some(&BudgetApproval::for_test()),
        )
        .unwrap();
        let arm = MockArm::default();
        let d = driver(&w, &arm, &intent);
        let before = w.ops.journal(&intent.operation_id).unwrap();
        for _ in 0..2 {
            assert_eq!(
                d.provision(&w.objects, &profile).unwrap_err().code,
                "seed_key_provenance_unproven"
            );
            assert!(arm.calls().is_empty());
            assert_eq!(w.ops.journal(&intent.operation_id).unwrap(), before);
        }
    }

    fn steps(w: &World, intent: &Intent) -> Vec<(String, String, StepOutcome)> {
        w.ops
            .journal(&intent.operation_id)
            .unwrap()
            .steps
            .into_iter()
            .map(|s| (s.action.resource, s.action.operation, s.outcome))
            .collect()
    }

    fn settled(observed: &str) -> StepOutcome {
        StepOutcome::Settled {
            observed: observed.into(),
        }
    }

    fn running(polls: usize) -> Vec<Result<Poll, ArmError>> {
        vec![Ok(Poll::Running); polls]
    }

    // --------------------------------------------------------- ITEM-009

    #[test]
    fn effects_need_the_actuator_claim_before_any_arm_call() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        w.ops.claim(&intent.operation_id, "worker-a", None).unwrap();
        let refused = Driver::new(&w.ops, &arm, &intent, "worker-b", None, 3);
        assert_eq!(refused.err().unwrap().code, "actuator_fence_unproven");
        assert!(arm.calls().is_empty());
        assert!(steps(&w, &intent).is_empty());
    }

    #[test]
    fn a_driver_holding_a_superseded_fence_generation_dispatches_nothing() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let old = driver(&w, &arm, &intent);
        let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
        Driver::new(&w.ops, &arm, &intent, "worker-b", Some(&stopped), 3).unwrap();
        // The former actuator kept running past its stop: its driver,
        // identity and token are all still live, but the store refuses its
        // generation before any ARM mutation.
        let refused = old.provision(&w.objects, &app_only()).unwrap_err();
        assert_eq!(refused.code, "actuator_fence_stale");
        assert!(arm.calls().is_empty());
        assert!(steps(&w, &intent).is_empty());
    }

    #[test]
    fn owned_resources_are_created_once_and_settled_from_exact_readback() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        d.provision(&w.objects, &standard()).unwrap();
        assert_eq!(
            steps(&w, &intent),
            [
                (ENV.into(), "verify".into(), settled("verified")),
                (STORE.into(), "create".into(), settled("created")),
                (APP1.into(), "create-app".into(), settled("created")),
            ]
        );
        let journal = w.ops.journal(&intent.operation_id).unwrap();
        assert_eq!(journal.steps[0].arm_operation, None);
        assert_eq!(journal.steps[2].arm_operation.as_deref(), Some("arm-op-2"));
        let calls = arm.calls();
        assert_eq!(calls.len(), 2, "the verified prerequisite is only read");
        assert!(
            calls
                .iter()
                .all(|c| c.owner == ours(T) && matches!(c.verb, Verb::Put { .. }))
        );
        // An identical rerun dispatches nothing.
        d.provision(&w.objects, &standard()).unwrap();
        assert_eq!(arm.calls().len(), 2);
        // No route, reader or client admission follows from provisioning.
        assert!(w.snapshot().record_for(T).is_none());
    }

    #[test]
    fn unknown_outcome_is_reconciled_through_the_persisted_operation_never_redispatched() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Pending("arm-op-slow"));
        arm.polls([Ok(Poll::Running), Err(ArmError::Unknown), Ok(Poll::Running)]);
        let error = d.provision(&w.objects, &app_only()).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::SERVICE_UNAVAILABLE, "cloud_outcome_unknown")
        );
        let journal = w.ops.journal(&intent.operation_id).unwrap();
        assert_eq!(journal.steps[0].outcome, StepOutcome::Uncertain {});
        assert_eq!(
            journal.steps[0].arm_operation.as_deref(),
            Some("arm-op-slow")
        );
        // Even a proven takeover resumes by polling, not by a new PUT.
        let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
        let resumed = Driver::new(&w.ops, &arm, &intent, "worker-b", Some(&stopped), 3).unwrap();
        arm.effect(&arm.calls()[0]);
        resumed.provision(&w.objects, &app_only()).unwrap();
        assert_eq!(arm.calls().len(), 1);
        assert_eq!(arm.polled.lock().unwrap().last().unwrap(), "arm-op-slow");
        assert_eq!(steps(&w, &intent)[0].2, settled("created"));
    }

    #[test]
    fn lost_dispatch_without_an_operation_id_stays_unknown() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Unknown);
        for _ in 0..2 {
            assert_eq!(
                d.provision(&w.objects, &app_only()).unwrap_err().code,
                "cloud_outcome_unknown"
            );
        }
        // Absence is no proof a lost PUT will never land: no redispatch.
        assert_eq!(arm.calls().len(), 1);
        assert_eq!(steps(&w, &intent)[0].2, StepOutcome::Uncertain {});
    }

    #[test]
    fn pre_existing_resources_are_refused_never_adopted() {
        for owner in ["unmanaged".to_owned(), ours(T), ours(OTHER)] {
            let w = world();
            let arm = arm_with_env();
            arm.put(APP1, app(&owner, &sha(APP1.as_bytes()), &[true]));
            let intent = reserved(&w);
            let d = driver(&w, &arm, &intent);
            assert_eq!(
                d.provision(&w.objects, &app_only()).unwrap_err().code,
                "resource_ownership_conflict"
            );
            assert!(arm.calls().is_empty());
            assert!(steps(&w, &intent).is_empty());
        }
    }

    #[test]
    fn collision_with_a_foreign_resource_settles_conflict() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Collide(app(
            &ours(OTHER),
            &sha(APP1.as_bytes()),
            &[true],
        )));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "resource_ownership_conflict"
        );
        assert_eq!(steps(&w, &intent)[0].2, settled("conflict"));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "resource_ownership_conflict"
        );
        assert_eq!(arm.calls().len(), 1);
    }

    #[test]
    fn revision_overlap_and_incomplete_inventory_are_never_proof() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        let config = sha(APP1.as_bytes());
        arm.script(Begin::Collide(app(&ours(T), &config, &[true, true])));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "revision_overlap"
        );
        let mut partial = app(&ours(T), &config, &[true]);
        partial.revisions = Revisions::Incomplete;
        arm.put(APP1, partial);
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "revision_inventory_incomplete"
        );
        // The active revision runs another configuration.
        let mut drifted = app(&ours(T), &sha(b"other"), &[true]);
        drifted.config_digest.clone_from(&config);
        arm.put(APP1, drifted);
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert_eq!(steps(&w, &intent)[0].2, StepOutcome::Uncertain {});
        arm.put(APP1, app(&ours(T), &config, &[false, true]));
        d.provision(&w.objects, &app_only()).unwrap();
        assert_eq!(arm.calls().len(), 1);
    }

    #[test]
    fn refused_create_with_absent_readback_settles_failed() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        let profile = ready(vec![desired(STORE, false, Ownership::Owned)]);
        arm.script(Begin::Refused("Quota Exceeded!"));
        assert_eq!(
            d.provision(&w.objects, &profile).unwrap_err().code,
            "cloud_action_failed"
        );
        assert_eq!(steps(&w, &intent)[0].2, settled("failed:QuotaExceeded"));
        // A settled failure is final for this operation: no retry dispatch.
        assert_eq!(
            d.provision(&w.objects, &profile).unwrap_err().code,
            "cloud_action_failed"
        );
        assert_eq!(arm.calls().len(), 1);
    }

    #[test]
    fn polled_failure_with_absent_readback_settles_failed() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Pending("arm-op-bad"));
        arm.polls([Ok(Poll::Failed("Bad Request".into()))]);
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "cloud_action_failed"
        );
        assert_eq!(steps(&w, &intent)[0].2, settled("failed:BadRequest"));
    }

    #[test]
    fn verified_prerequisites_are_only_read() {
        let config = sha(ENV.as_bytes());
        let cases = [
            (None, "prerequisite_missing"),
            (Some(plain(None, &sha(b"drift"))), "prerequisite_mismatch"),
            (
                Some(plain(Some(&ours(OTHER)), &config)),
                "resource_ownership_conflict",
            ),
        ];
        for (found, code) in cases {
            let w = world();
            let arm = MockArm::default();
            if let Some(found) = found {
                arm.put(ENV, found);
            }
            let intent = reserved(&w);
            let d = driver(&w, &arm, &intent);
            assert_eq!(d.provision(&w.objects, &standard()).unwrap_err().code, code);
            assert!(arm.calls().is_empty());
            assert!(steps(&w, &intent).is_empty());
        }
        let w = world();
        let arm = arm_with_env();
        *arm.read_fails.lock().unwrap() = true;
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        assert_eq!(
            d.provision(&w.objects, &standard()).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert!(arm.calls().is_empty());
    }

    #[test]
    fn provisioning_needs_an_uncancelled_reservation() {
        let w = world();
        let arm = arm_with_env();
        let intent = w.intent_for_t(KEY);
        let d = driver(&w, &arm, &intent);
        assert_eq!(
            d.provision(&w.objects, &standard()).unwrap_err().code,
            "operation_not_provisionable"
        );
        reserve(&w.ops, &w.objects, &intent, NOW).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        assert_eq!(
            d.provision(&w.objects, &standard()).unwrap_err().code,
            "operation_not_provisionable"
        );
        assert!(arm.calls().is_empty());
    }

    // --------------------------------------------------------- ITEM-011

    #[test]
    fn preflight_refuses_every_missing_proof_for_a_resolved_profile() {
        let w = world();
        let intent = w.intent_for_t(KEY);
        let loaded = w.ops.load(&intent.operation_id).unwrap();
        let resolved = Profile::resolve(&loaded).unwrap();
        let profile = || resolved.clone();
        let (q, b) = (Qualification::for_test(), BudgetApproval::for_test());
        let small = QuotaProof::for_test(Demand {
            cores_milli: resolved.peak().cores_milli - 1,
            ..PEAK
        });
        let room = QuotaProof::for_test(PEAK);
        let cases = [
            (None, Some(&room), Some(&b), "qualification_missing"),
            (Some(&q), None, Some(&b), "quota_unproven"),
            (Some(&q), Some(&small), Some(&b), "quota_exceeded"),
            (Some(&q), Some(&room), None, "budget_unapproved"),
        ];
        for (q, quota, b, expected) in cases {
            let error = match aca::preflight(profile(), q, quota, b) {
                Err(error) => error,
                Ok(_) => panic!("preflight did not refuse missing proof: {expected}"),
            };
            assert_eq!(error.code, expected);
        }
        let owned = |resource| desired(resource, true, Ownership::Owned);
        for invalid in [
            Profile::for_test(vec![owned(APP1), owned(APP1)], PEAK),
            Profile::for_test(vec![owned(APP1), owned(ENV), owned(STORE)], PEAK),
            Profile::for_test(Vec::new(), PEAK),
        ] {
            let error = aca::preflight(invalid, Some(&q), Some(&room), Some(&b))
                .err()
                .unwrap();
            assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        }
        assert!(aca::preflight(profile(), Some(&q), Some(&room), Some(&b)).is_ok());
    }

    #[test]
    fn cancel_cleanup_deletes_only_created_apps_and_retains_everything_else() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        assert_eq!(
            d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
                .unwrap_err()
                .code,
            "operation_not_cancelled"
        );
        d.provision(&w.objects, &standard()).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
            .unwrap();
        d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
            .unwrap();
        let deletes: Vec<_> = arm
            .calls()
            .into_iter()
            .filter(|c| c.verb == Verb::Delete)
            .map(|c| c.resource)
            .collect();
        assert_eq!(deletes, [APP1]);
        assert!(arm.get(APP1).is_none());
        assert!(arm.get(STORE).is_some() && arm.get(ENV).is_some());
        let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
    }

    #[test]
    fn cleanup_resolves_unknown_creates_by_owner_tag_before_deleting() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Pending("arm-op-slow"));
        arm.polls(running(3));
        d.provision(&w.objects, &app_only()).unwrap_err();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.polls(running(3));
        assert_eq!(
            d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // The late PUT lands; cleanup proves it ours, then deletes it.
        arm.effect(&arm.calls()[0]);
        d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
            .unwrap();
        assert!(arm.get(APP1).is_none());
        let outcomes: Vec<_> = steps(&w, &intent).into_iter().map(|s| (s.1, s.2)).collect();
        assert_eq!(
            outcomes,
            [
                ("create-app".to_owned(), settled("created")),
                ("delete-app".to_owned(), settled("deleted")),
            ]
        );
        w.ops.release(&w.objects, &intent, NOW).unwrap();
    }

    /// Creates APP1 for `T`, activates its route and seals the create.
    fn activated(w: &World, arm: &MockArm) -> (Intent, String) {
        let intent = reserved(w);
        driver(w, arm, &intent)
            .provision(&w.objects, &app_only())
            .unwrap();
        let receipt = activate(
            &w.ops,
            &w.objects,
            &intent,
            &writer_route(T),
            &sha(b"p"),
            NOW,
        )
        .unwrap();
        w.ops.release(&w.objects, &intent, NOW).unwrap();
        (intent, admin::receipt_digest(&receipt))
    }

    fn retirement(w: &World, expected_receipt: &str) -> Intent {
        w.ops
            .accept(
                ADMIN,
                "retire-t",
                &Payload::Retire {
                    tenant_id: T.into(),
                    expected_receipt: expected_receipt.into(),
                    reason: "offboarded".into(),
                    data_disposition: DataDisposition::Retain,
                },
                &[],
                NOW,
            )
            .unwrap()
            .intent
    }

    #[test]
    fn retirement_removes_the_route_stops_apps_and_retains_data() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let credential = w.snapshot().live_credential("aaaaaaaaaaaa", NOW);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "retirement_unverified"
        );
        d.reserve_retirement(&w.objects, NOW).unwrap();
        d.reserve_retirement(&w.objects, NOW).unwrap();
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        assert!(w.snapshot().record_for(T).is_none());
        assert!(matches!(
            w.snapshot().lifecycle(T).unwrap().slot,
            Slot::Released { .. }
        ));
        // The app and its data remain; no revision is active.
        assert_eq!(
            arm.get(APP1).unwrap(),
            app(&ours(T), &sha(APP1.as_bytes()), &[false])
        );
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert_eq!(
            w.snapshot().live_credential("aaaaaaaaaaaa", NOW),
            credential
        );
        // No writer claim or failover after retirement.
        assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
        // Idempotent afterwards.
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap().digest(),
            sealed.digest()
        );
        assert_eq!(arm.count(&Verb::Stop), 1);
    }

    #[test]
    fn retirement_refuses_unverified_receipts() {
        let w = world();
        let arm = MockArm::default();
        // Before any activation there is nothing to verify against.
        let early = retirement(&w, &sha(b"receipt"));
        assert_eq!(
            driver(&w, &arm, &early)
                .reserve_retirement(&w.objects, NOW)
                .unwrap_err()
                .code,
            "retirement_receipt_mismatch"
        );
        let w = world();
        activated(&w, &arm);
        let wrong = retirement(&w, &sha(b"receipt"));
        assert_eq!(
            driver(&w, &arm, &wrong)
                .reserve_retirement(&w.objects, NOW)
                .unwrap_err()
                .code,
            "retirement_receipt_mismatch"
        );
        assert!(w.snapshot().record_for(T).is_some());
        assert!(matches!(
            w.snapshot().lifecycle(T).unwrap().slot,
            Slot::Released { .. }
        ));
    }

    #[test]
    fn retirement_resumes_after_an_unknown_stop_and_cannot_be_cancelled_back() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        let journal = w.ops.journal(&intent.operation_id).unwrap();
        assert_eq!(
            aca::terminal_ready(&journal, &intent.payload, &TerminalOutcome::Retired)
                .unwrap_err()
                .code,
            "retirement_incomplete"
        );
        arm.script(Begin::Pending("arm-op-stop"));
        arm.polls(running(3));
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert!(w.snapshot().record_for(T).is_none());
        assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
        assert_eq!(
            request_cancel(&w.ops, &w.objects, &intent, NOW)
                .unwrap_err()
                .code,
            "retirement_in_progress"
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        let stop = arm
            .calls()
            .into_iter()
            .find(|c| c.verb == Verb::Stop)
            .unwrap();
        arm.effect(&stop);
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
        assert_eq!(arm.count(&Verb::Stop), 1);
    }

    // ----------------- ITEM-011/020: no new delete or stop without a fence

    fn steps_for(w: &World, intent: &Intent, operation: &str) -> Vec<StepOutcome> {
        steps(w, intent)
            .into_iter()
            .filter(|s| s.1 == operation)
            .map(|s| s.2)
            .collect()
    }

    /// A cancel cleanup whose created app needs a new delete, on an adapter
    /// without a proven ownership fence, refuses before recording it: no
    /// step, no begin, the app stays and the seal keeps waiting. Once the
    /// app is gone, the same cleanup settles it `absent` read-only.
    #[test]
    fn cleanup_without_a_delete_fence_refuses_before_recording_and_settles_absence() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        d.provision(&w.objects, &standard()).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        *arm.deletes_unproven.lock().unwrap() = true;
        let guards = Guards::new(w.memory.clone(), TARGET);
        for _ in 0..2 {
            assert_eq!(
                d.cleanup(&w.objects, &guards).unwrap_err().code,
                "delete_fence_unproven"
            );
        }
        // The refusal reports only what it did not do, not the app's state.
        let refused = d.cleanup(&w.objects, &guards).unwrap_err();
        assert_eq!(refused.code, "delete_fence_unproven");
        assert!(
            refused
                .message
                .contains("no delete was recorded or dispatched")
                && refused
                    .message
                    .contains("operator reconciliation is required")
                && !refused.message.contains("left in place"),
            "{}",
            refused.message
        );
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert!(steps_for(&w, &intent, "delete-app").is_empty());
        assert!(arm.get(APP1).is_some());
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // Removed out of band: a read-only absence needs no delete.
        arm.resources.lock().unwrap().remove(APP1);
        d.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert_eq!(steps_for(&w, &intent, "delete-app"), [settled("absent")]);
        let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
    }

    /// A delete journaled before the adapter lost the capability keeps
    /// resuming by its persisted handle; one with no handle stays unknown
    /// (never redispatched, never settled from the readback alone).
    #[test]
    fn journaled_deletes_resume_without_a_delete_fence_and_handleless_ones_stay_unknown() {
        for handle in [true, false] {
            let w = world();
            let arm = arm_with_env();
            let intent = reserved(&w);
            let d = driver(&w, &arm, &intent);
            d.provision(&w.objects, &standard()).unwrap();
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            arm.script(if handle {
                Begin::Pending("arm-op-delete")
            } else {
                Begin::Unknown
            });
            arm.polls(running(3));
            assert_eq!(
                d.cleanup(&w.objects, &guards).unwrap_err().code,
                "cloud_outcome_unknown"
            );
            *arm.deletes_unproven.lock().unwrap() = true;
            let delete = arm
                .calls()
                .into_iter()
                .find(|c| c.verb == Verb::Delete)
                .unwrap();
            arm.effect(&delete);
            let before = arm.polled.lock().unwrap().len();
            let resumed = d.cleanup(&w.objects, &guards);
            assert_eq!(arm.count(&Verb::Delete), 1, "never redispatched");
            if handle {
                resumed.unwrap();
                let polled = arm.polled.lock().unwrap().split_off(before);
                assert!(!polled.is_empty());
                assert!(polled.iter().all(|p| p == "arm-op-delete"));
                assert_eq!(steps_for(&w, &intent, "delete-app"), [settled("deleted")]);
            } else {
                assert_eq!(resumed.unwrap_err().code, "cloud_outcome_unknown");
                assert_eq!(
                    steps_for(&w, &intent, "delete-app"),
                    [StepOutcome::Uncertain {}]
                );
            }
        }
    }

    /// A retirement whose app needs a new stop, on an adapter without a
    /// proven ownership fence, refuses before the guard or the route
    /// changes: nothing is journaled past the plan, nothing dispatched.
    /// Stopped out of band, the same retirement seals with no stop.
    #[test]
    fn retirement_without_a_stop_fence_refuses_before_the_guard_and_route() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        *arm.stops_unproven.lock().unwrap() = true;
        let before = steps(&w, &intent);
        let route = w.snapshot().record_for(T).cloned();
        for _ in 0..2 {
            assert_eq!(
                d.retire(&w.objects, &guards, NOW).unwrap_err().code,
                "stop_fence_unproven"
            );
        }
        assert_eq!(steps(&w, &intent), before);
        assert_eq!(w.snapshot().record_for(T).cloned(), route);
        assert!(route.is_some());
        assert!(guards.current().unwrap().is_none());
        assert_eq!(arm.count(&Verb::Stop), 0);
        // An incomplete inventory, even of inactive revisions, proves no
        // stop: still refused, and the message asserts no app state.
        let mut partial = app(&ours(T), &sha(APP1.as_bytes()), &[false]);
        partial.revisions = Revisions::Incomplete;
        arm.put(APP1, partial);
        let refused = d.retire(&w.objects, &guards, NOW).unwrap_err();
        assert_eq!(refused.code, "stop_fence_unproven");
        assert!(
            refused
                .message
                .contains("no stop was recorded or dispatched")
                && refused
                    .message
                    .contains("operator reconciliation is required")
                && !refused.message.contains("running"),
            "{}",
            refused.message
        );
        assert_eq!(steps(&w, &intent), before);
        assert_eq!(w.snapshot().record_for(T).cloned(), route);
        assert!(guards.current().unwrap().is_none());
        assert_eq!(arm.count(&Verb::Stop), 0);
        // Stopped out of band: the readback settles it with no dispatch.
        arm.put(APP1, app(&ours(T), &sha(APP1.as_bytes()), &[false]));
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        assert!(w.snapshot().record_for(T).is_none());
        assert_eq!(arm.count(&Verb::Stop), 0);
        assert_eq!(steps_for(&w, &intent, "stop-app"), [settled("stopped")]);
    }

    /// The route was already removed (an earlier run failed its readback
    /// before recording the stop): a needed new stop is still refused,
    /// with no step and no dispatch, and the route stays removed.
    #[test]
    fn retirement_without_a_stop_fence_after_route_removal_leaves_it_removed() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        *arm.read_fails.lock().unwrap() = true;
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert!(w.snapshot().record_for(T).is_none());
        assert!(steps_for(&w, &intent, "stop-app").is_empty());
        *arm.read_fails.lock().unwrap() = false;
        *arm.stops_unproven.lock().unwrap() = true;
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "stop_fence_unproven"
        );
        assert!(w.snapshot().record_for(T).is_none());
        assert!(steps_for(&w, &intent, "stop-app").is_empty());
        assert_eq!(arm.count(&Verb::Stop), 0);
        assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
    }

    /// A stop journaled before the adapter lost the capability resumes by
    /// its handle; one with no handle stays unknown even once the app reads
    /// stopped (it may still act), and is never redispatched.
    #[test]
    fn journaled_stops_resume_without_a_stop_fence_and_handleless_ones_stay_unknown() {
        for handle in [true, false] {
            let w = world();
            let arm = MockArm::default();
            let (_, receipt) = activated(&w, &arm);
            let intent = retirement(&w, &receipt);
            let d = driver(&w, &arm, &intent);
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            arm.script(if handle {
                Begin::Pending("arm-op-stop")
            } else {
                Begin::Unknown
            });
            arm.polls(running(3));
            assert_eq!(
                d.retire(&w.objects, &guards, NOW).unwrap_err().code,
                "cloud_outcome_unknown"
            );
            *arm.stops_unproven.lock().unwrap() = true;
            let stop = arm
                .calls()
                .into_iter()
                .find(|c| c.verb == Verb::Stop)
                .unwrap();
            arm.effect(&stop);
            let resumed = d.retire(&w.objects, &guards, NOW);
            assert_eq!(arm.count(&Verb::Stop), 1, "never redispatched");
            if handle {
                assert_eq!(resumed.unwrap().outcome(), &TerminalOutcome::Retired);
            } else {
                assert_eq!(resumed.unwrap_err().code, "cloud_outcome_unknown");
                assert_eq!(
                    steps_for(&w, &intent, "stop-app"),
                    [StepOutcome::Uncertain {}]
                );
            }
        }
    }

    #[test]
    fn lost_route_removal_acknowledgement_is_resolved_by_readback() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        w.memory.fault(Op::Put, CONTROL, Fault::After, 0, 1);
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
    }

    /// ITEM-011 crash boundaries after the stops: the `retired` seal or the
    /// slot release is lost (not applied, or applied with its ack lost).
    /// Until a rerun the tenant stays unrouted and nothing can cancel it
    /// back; the rerun converges on one seal and a released slot with no
    /// second stop, no delete, no route and the guard still held.
    #[test]
    fn a_lost_retired_seal_or_release_is_recovered_by_rerunning_retirement() {
        // (needle, fault, skip): the release is the second control write.
        let cases = [
            ("terminal.json", Fault::Before, 0),
            ("terminal.json", Fault::After, 0),
            (CONTROL, Fault::Before, 1),
            (CONTROL, Fault::After, 1),
        ];
        for (needle, fault, skip) in cases {
            let case = format!("{needle} {fault:?}");
            let w = world();
            let arm = MockArm::default();
            let (_, receipt) = activated(&w, &arm);
            let intent = retirement(&w, &receipt);
            let d = driver(&w, &arm, &intent);
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            // Records, when the faulted write is attempted, whether the
            // seal already exists: proof the fault hit the intended write.
            let fired = Arc::new(Mutex::new(None::<bool>));
            let seal = {
                let (memory, fired) = (w.memory.clone(), fired.clone());
                let id = intent.operation_id.clone();
                move || {
                    let sealed = memory
                        .names()
                        .iter()
                        .any(|n| n.contains(&id) && n.ends_with("terminal.json"));
                    *fired.lock().unwrap() = Some(sealed);
                }
            };
            if skip == 0 {
                w.memory.hook(Op::Put, needle, seal);
            } else {
                let memory = w.memory.clone();
                w.memory
                    .hook(Op::Put, needle, move || memory.hook(Op::Put, needle, seal));
            }
            w.memory.fault(Op::Put, needle, fault, skip, 1);
            let first = d.retire(&w.objects, &guards, NOW);
            assert_eq!(
                *fired.lock().unwrap(),
                Some(needle == CONTROL),
                "{case}: the fault hit the seal, or the release after it"
            );
            if matches!(fault, Fault::Before) {
                assert!(first.is_err(), "{case}: the fault must interrupt");
            }
            // An applied-but-unacknowledged write is resolved by readback.
            if let Err(error) = &first {
                assert!(w.snapshot().record_for(T).is_none(), "{case}");
                assert!(
                    matches!(
                        w.snapshot().lifecycle(T).unwrap().slot,
                        Slot::Reserved {
                            cancellation_requested: false,
                            ..
                        }
                    ),
                    "{case}: {error:?}"
                );
                assert_eq!(
                    request_cancel(&w.ops, &w.objects, &intent, NOW)
                        .unwrap_err()
                        .code,
                    "retirement_in_progress",
                    "{case}"
                );
                assert!(
                    matches!(
                        w.snapshot().lifecycle(T).unwrap().slot,
                        Slot::Reserved {
                            cancellation_requested: false,
                            ..
                        }
                    ),
                    "{case}: a refused cancel changes nothing"
                );
            }
            let calls = arm.calls().len();
            let sealed = match first {
                Ok(sealed) => sealed,
                Err(_) => d.retire(&w.objects, &guards, NOW).unwrap(),
            };
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired, "{case}");
            assert!(
                matches!(&w.snapshot().lifecycle(T).unwrap().slot,
                    Slot::Released { terminal_digest, .. } if terminal_digest == sealed.digest()),
                "{case}"
            );
            assert_eq!(
                d.retire(&w.objects, &guards, NOW).unwrap().digest(),
                sealed.digest(),
                "{case}"
            );
            assert_eq!(arm.calls().len(), calls, "{case}: no cloud call on rerun");
            assert_eq!(arm.count(&Verb::Stop), 1, "{case}");
            assert_eq!(arm.count(&Verb::Delete), 0, "{case}");
            assert_eq!(
                arm.get(APP1).unwrap(),
                app(&ours(T), &sha(APP1.as_bytes()), &[false]),
                "{case}: the app and its data remain"
            );
            assert!(w.snapshot().record_for(T).is_none(), "{case}");
            assert_eq!(
                guards.current().unwrap().unwrap().state,
                guard::State::Held,
                "{case}"
            );
        }
    }

    #[test]
    fn cancelled_retirement_keeps_the_route() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "operation_cancelled"
        );
        assert!(w.snapshot().record_for(T).is_some());
        assert_eq!(arm.count(&Verb::Stop), 0);
        assert!(guards.current().unwrap().is_none_or(
            |g| g.operation_id != intent.operation_id || g.state == guard::State::Released
        ));
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    // --------------------------------------------------------- ITEM-010

    fn seed() -> Seed {
        Seed {
            lineage: LINEAGE,
            digest: sha(b"seed"),
        }
    }

    #[test]
    fn seed_is_recorded_once_and_never_rekeyed() {
        let w = world();
        let intent = reserved(&w);
        let id = &intent.operation_id;
        w.ops.claim(id, "worker-a", None).unwrap();
        assert!(recorded_seed(&w.ops.journal(id).unwrap()).is_none());
        w.ops
            .record_seed(id, &w.ops.fence_now(id, "worker-a"), &seed())
            .unwrap();
        w.ops
            .record_seed(id, &w.ops.fence_now(id, "worker-a"), &seed())
            .unwrap();
        assert_eq!(recorded_seed(&w.ops.journal(id).unwrap()), Some(seed()));
        for other in [
            Seed {
                lineage: 0x78,
                ..seed()
            },
            Seed {
                digest: sha(b"other"),
                ..seed()
            },
        ] {
            assert_eq!(
                w.ops
                    .record_seed(id, &w.ops.fence_now(id, "worker-a"), &other)
                    .unwrap_err()
                    .code,
                "seed_mismatch"
            );
        }
        let zero = Seed {
            lineage: 0,
            ..seed()
        };
        assert_eq!(
            w.ops
                .record_seed(id, &w.ops.fence_now(id, "worker-a"), &zero)
                .unwrap_err()
                .status,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }

    fn authority(w: &World) -> AuthorityStore {
        AuthorityStore::new(w.memory.clone(), TARGET.into())
    }

    fn establish(
        w: &World,
        store: &AuthorityStore,
        intent: &Intent,
    ) -> Result<crate::server::authority::Observed, ApiError> {
        let sets = cloud_backup::Sets::new(store.objects(), store.objects(), true, TARGET.into());
        establish_authority(
            &w.ops,
            &w.objects,
            &sets,
            &w.ops.fence_now(&intent.operation_id, "worker-a"),
            intent,
            "install-1",
            "scope-1",
        )
    }

    fn seeded(w: &World) -> Intent {
        let intent = reserved(w);
        let id = &intent.operation_id;
        w.ops.claim(id, "worker-a", None).unwrap();
        w.ops
            .record_seed(id, &w.ops.fence_now(id, "worker-a"), &seed())
            .unwrap();
        intent
    }

    #[test]
    fn authority_is_created_for_the_seed_and_never_reset() {
        let w = world();
        let intent = reserved(&w);
        let store = authority(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        w.ops.claim(&intent.operation_id, "worker-a", None).unwrap();
        assert_eq!(
            establish(&w, &store, &intent).unwrap_err().code,
            "seed_unrecorded"
        );
        assert!(guards.current().unwrap().is_none());
        w.ops
            .record_seed(
                &intent.operation_id,
                &w.ops.fence_now(&intent.operation_id, "worker-a"),
                &seed(),
            )
            .unwrap();
        let observed = establish(&w, &store, &intent).unwrap();
        assert_eq!(observed.record.lineage, format!("{LINEAGE:016x}"));
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::WriteEnabled
        );
        assert_eq!(
            establish(&w, &store, &intent).unwrap().record,
            observed.record
        );
        // The route stays absent: no client write is admitted yet.
        assert!(w.snapshot().record_for(T).is_none());

        // An authority of any other identity is refused, never reset.
        let w = world();
        let intent = seeded(&w);
        let store = authority(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        store
            .create("install-1", "scope-1", "0000000000000078")
            .unwrap();
        let before = store.read().unwrap();
        assert_eq!(
            establish(&w, &store, &intent).unwrap_err().code,
            "authority_identity_mismatch"
        );
        // Even the barrier must leave a foreign authority untouched.
        assert_eq!(store.read().unwrap().etag, before.etag);
        assert_eq!(store.read().unwrap().record, before.record);
        assert_eq!(
            w.memory.raw(&format!("{TARGET}authority.json")).unwrap(),
            serde_json::to_vec(&before.record).unwrap()
        );
        assert!(guards.current().unwrap().is_none());
    }

    /// DD-009 CR-S5-L5: the authority record takes the writer profile the
    /// control state marked at the tenant's create, so both markers agree.
    /// An unmarked tenant gets a legacy record, as before. An existing
    /// record with the other profile, either way, is refused
    /// `authority_identity_mismatch` and never rewritten.
    #[test]
    fn dd009_authority_takes_the_tenant_writer_profile() {
        use crate::server::authority::WriterProfile;
        let profile = WriterProfile::DisposableV1;
        let mark = |w: &World, intent: &Intent| {
            w.objects
                .update(NOW, |current| {
                    current.mark_writer_profile(T, &intent.operation_id, profile)
                })
                .unwrap();
        };
        let raw = |w: &World| w.memory.raw(&format!("{TARGET}authority.json"));

        let w = world();
        let intent = seeded(&w);
        mark(&w, &intent);
        let store = authority(&w);
        let observed = establish(&w, &store, &intent).unwrap();
        assert_eq!(observed.record.writer_profile, Some(profile));
        assert_eq!(
            establish(&w, &store, &intent).unwrap().record,
            observed.record
        );

        let w = world();
        let intent = seeded(&w);
        let store = authority(&w);
        let observed = establish(&w, &store, &intent).unwrap();
        assert_eq!(observed.record.writer_profile, None);

        for marked in [true, false] {
            let w = world();
            let intent = seeded(&w);
            if marked {
                mark(&w, &intent);
            }
            let store = authority(&w);
            store
                .create_profiled(
                    "install-1",
                    "scope-1",
                    &format!("{LINEAGE:016x}"),
                    (!marked).then_some(profile),
                )
                .unwrap();
            let before = raw(&w);
            assert_eq!(
                establish(&w, &store, &intent).unwrap_err().code,
                "authority_identity_mismatch",
                "marked: {marked}"
            );
            assert_eq!(raw(&w), before, "marked: {marked}");
        }
    }

    /// ITEM-010 install boundary, both installer designs: establishing
    /// authority does not install the seed, and nothing else has to stop
    /// a writer that opened anything but the seeded database. Its real
    /// startup claim refuses, without writing, every other lineage: none
    /// (no database), a fresh `--create-if-missing` database or another
    /// seed. Only the recorded seed lineage claims. Before authority exists
    /// it refuses as missing. A missing install fails closed at the
    /// writer, never success-shaped. This pins existing composition; it
    /// installs nothing and proves no storage isolation (OD-002).
    #[test]
    fn only_the_seeded_lineage_claims_the_established_authority() {
        use crate::server::writer_authority::claim;
        let refused = |store: AuthorityStore, lineage: Option<u64>| {
            claim(store, lineage).err().expect("startup must refuse")
        };
        let w = world();
        let intent = seeded(&w);
        let store = authority(&w);
        assert!(
            refused(authority(&w), Some(LINEAGE)).starts_with("writer_authority_missing: "),
            "no authority before establishment"
        );
        let established = establish(&w, &store, &intent).unwrap().record;
        for lineage in [None, Some(LINEAGE + 1), Some(0x78)] {
            let error = refused(authority(&w), lineage);
            assert!(
                error.starts_with("writer_authority_lineage_mismatch: "),
                "{lineage:?}: {error}"
            );
            assert_eq!(store.read().unwrap().record, established, "{lineage:?}");
        }
        let fence = claim(authority(&w), Some(LINEAGE)).unwrap();
        assert_eq!(fence.epoch(), Some(1));
        let claimed = store.read().unwrap().record;
        assert_eq!(claimed.lineage, format!("{LINEAGE:016x}"));
        assert!(claimed.writer_id.is_some());
    }

    const MANIFEST: &str = "1111111111111111111111111111111111111111111111111111111111111111";

    /// A seeded, guarded, serving authority with a first checkpoint.
    fn serving(w: &World) -> (Intent, AuthorityStore) {
        let intent = seeded(w);
        let store = authority(w);
        let prepared = establish(w, &store, &intent).unwrap();
        let (claim, observed) = store.claim(&prepared, NOW).unwrap();
        let head = HeadRef {
            epoch: claim.epoch,
            set_id: "20240101T000000Z-0123456789abcdef".into(),
            manifest_sha256: MANIFEST.into(),
            index_sha256: None,
            sequence: 1,
            chain_sha256: "2".repeat(64),
        };
        store.advance_head(&claim, &observed, head).unwrap();
        (intent, store)
    }

    fn readiness(tenant: &str) -> Readiness {
        Readiness {
            archive_manifest_sha256: MANIFEST.into(),
            writer: app(&ours(tenant), &sha(APP1.as_bytes()), &[false, true]),
            policy_generation_required: 3,
            policy_generation_observed: 3,
            route: Route {
                tenant: tenant.into(),
                ..route()
            },
            served: Served::for_test(&format!("writer-{T}.internal"), 1),
            projection_generation: 0,
            authenticated: true,
        }
    }

    /// A clockless readiness is admitted only on the writer's own echo of
    /// this operation's pending admission at a generation at least the one
    /// published for it.
    #[test]
    fn a_clockless_readiness_needs_the_writers_echo_of_this_pending_admission() {
        let w = world();
        let (intent, store) = serving(&w);
        let op = intent.operation_id.clone();
        let echo = |operation: &str, generation: u64, published: u64| Readiness {
            served: Served::for_test(&format!("writer-{T}.internal"), 1)
                .pending_for_test(operation, generation),
            projection_generation: published,
            ..readiness(T)
        };
        let other = "f".repeat(32);
        for case in [
            echo(&other, 2, 2),
            echo(&op, 1, 2),
            echo(&op, 0, 0),
            echo(&op, 2, 0),
            Readiness {
                projection_generation: 2,
                ..readiness(T)
            },
        ] {
            assert_eq!(
                prove(&w.ops, &store, &intent, &case, None)
                    .unwrap_err()
                    .code,
                "projection_freshness_unproven"
            );
        }
        let causal = prove(&w.ops, &store, &intent, &echo(&op, 2, 2), None).unwrap();
        let later = prove(&w.ops, &store, &intent, &echo(&op, 3, 2), None).unwrap();
        let clock = projection::ClockProof::for_test(50);
        let clocked = prove(&w.ops, &store, &intent, &echo(&op, 2, 2), Some(&clock)).unwrap();
        assert_eq!((causal.epoch, causal.lineage), (1, LINEAGE));
        assert_ne!(causal.digest, later.digest);
        assert_ne!(causal.digest, clocked.digest);
        // The echo never waives the readiness checks themselves.
        let mut moved = echo(&op, 2, 2);
        moved.policy_generation_observed = 2;
        assert_eq!(
            prove(&w.ops, &store, &intent, &moved, None)
                .unwrap_err()
                .code,
            "readiness_unproven"
        );
    }

    #[test]
    fn readiness_needs_clock_authority_archive_writer_and_policy_proof() {
        let w = world();
        let (intent, store) = serving(&w);
        let clock = projection::ClockProof::for_test(50);
        let error = prove(&w.ops, &store, &intent, &readiness(T), None).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "projection_freshness_unproven"
            )
        );
        let config = sha(APP1.as_bytes());
        let mut incomplete = readiness(T);
        incomplete.writer.revisions = Revisions::Incomplete;
        let cases = [
            Readiness {
                archive_manifest_sha256: "3".repeat(64),
                ..readiness(T)
            },
            readiness(OTHER),
            Readiness {
                writer: app(&ours(T), &config, &[true, true]),
                ..readiness(T)
            },
            Readiness {
                policy_generation_observed: 2,
                ..readiness(T)
            },
            Readiness {
                policy_generation_required: 0,
                policy_generation_observed: 0,
                ..readiness(T)
            },
            incomplete,
            // The writer answered at another endpoint, or at another epoch.
            Readiness {
                served: Served::for_test("writer-other.internal", 1),
                ..readiness(T)
            },
            Readiness {
                served: Served::for_test(&format!("writer-{T}.internal"), 2),
                ..readiness(T)
            },
        ];
        for case in &cases {
            assert_eq!(
                prove(&w.ops, &store, &intent, case, Some(&clock))
                    .unwrap_err()
                    .code,
                "readiness_unproven"
            );
        }
        let proof = prove(&w.ops, &store, &intent, &readiness(T), Some(&clock)).unwrap();
        assert_eq!((proof.epoch, proof.lineage), (1, LINEAGE));
        // A recovering authority (no first checkpoint) proves nothing.
        let w = world();
        let intent = seeded(&w);
        let store = authority(&w);
        establish(&w, &store, &intent).unwrap();
        assert_eq!(
            prove(&w.ops, &store, &intent, &readiness(T), Some(&clock))
                .unwrap_err()
                .code,
            "readiness_unproven"
        );
    }

    #[test]
    fn served_observation_binds_internal_ingress_of_the_named_app_and_writer_ready() {
        let id = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.App/containerApps/vlw-abc";
        let fqdn = "vlw-abc.internal.blue-1.westus2.azurecontainerapps.io";
        let app = |external: Value, fqdn: &str| {
            serde_json::json!({
                "id": id,
                "properties": {"configuration": {"ingress": {
                    "external": external, "fqdn": fqdn, "allowInsecure": false
                }}}
            })
        };
        let ready = serde_json::json!({"status": "ready", "mode": "writer", "epoch": 7});
        assert_eq!(
            Served::observe(id, &app(Value::Bool(false), fqdn), &ready),
            Some(Served::for_test(fqdn, 7))
        );
        let refused = [
            (app(Value::Bool(true), fqdn), ready.clone()),
            (app(Value::Null, fqdn), ready.clone()),
            (
                app(
                    Value::Bool(false),
                    "vlw-abc.blue-1.westus2.azurecontainerapps.io",
                ),
                ready.clone(),
            ),
            (
                app(
                    Value::Bool(false),
                    "vlw-other.internal.blue-1.westus2.azurecontainerapps.io",
                ),
                ready.clone(),
            ),
            (
                app(Value::Bool(false), "vlw-abc.internal.Blue.io"),
                ready.clone(),
            ),
            (
                app(Value::Bool(false), fqdn),
                serde_json::json!({"status": "ready", "mode": "reader", "epoch": 7}),
            ),
            (
                app(Value::Bool(false), fqdn),
                serde_json::json!({"status": "ready", "mode": "writer", "epoch": 0}),
            ),
            (
                app(Value::Bool(false), fqdn),
                serde_json::json!({"status": "starting", "mode": "writer", "epoch": 7}),
            ),
            (
                app(Value::Bool(false), fqdn),
                serde_json::json!({"status": "ready", "mode": "writer", "epoch": "7"}),
            ),
        ];
        for (app, ready) in &refused {
            assert_eq!(Served::observe(id, app, ready), None, "{app} {ready}");
        }
        let op = "a".repeat(32);
        let pending = serde_json::json!({"status": "ready", "mode": "writer", "epoch": 7,
            "generation": 2, "admission": "pending", "operation_id": op});
        assert_eq!(
            Served::observe(id, &app(Value::Bool(false), fqdn), &pending),
            Some(Served::for_test(fqdn, 7).pending_for_test(&op, 2))
        );
        for (key, value) in [
            ("admission", serde_json::json!("routed")),
            ("operation_id", serde_json::json!("A".repeat(32))),
            ("operation_id", serde_json::json!("a".repeat(31))),
            ("generation", serde_json::json!("2")),
            ("generation", serde_json::json!(-1)),
            ("minimum_generation", serde_json::json!("2")),
            ("minimum_generation", serde_json::json!(1.5)),
        ] {
            let mut body = pending.clone();
            body[key] = value;
            assert_eq!(
                Served::observe(id, &app(Value::Bool(false), fqdn), &body),
                None
            );
        }
        for key in ["admission", "operation_id"] {
            let mut body = pending.clone();
            body.as_object_mut().unwrap().remove(key);
            assert_eq!(
                Served::observe(id, &app(Value::Bool(false), fqdn), &body),
                None
            );
        }
        let mut insecure = app(Value::Bool(false), fqdn);
        insecure["properties"]["configuration"]["ingress"]["allowInsecure"] = Value::Bool(true);
        let mut other = app(Value::Bool(false), fqdn);
        other["id"] = Value::String(id.replace("vlw-abc", "vlw-xyz"));
        for app in [insecure, other] {
            assert_eq!(Served::observe(id, &app, &ready), None);
        }
        assert_eq!(
            Served::observe("/not/an/app", &app(Value::Bool(false), fqdn), &ready),
            None
        );
    }

    #[test]
    fn credential_delivery_needs_acknowledgement_and_replacement_revokes() {
        let w = world();
        let id = &w.intent_for_t(KEY).operation_id;
        let unacknowledged = |w: &World| w.ops.delivered(id).unwrap_err().code;
        assert_eq!(unacknowledged(&w), "credential_delivery_unacknowledged");
        w.ops.issue_candidate(id, "cand-a").unwrap();
        assert_eq!(w.ops.issue_candidate(id, "cand-a").unwrap().generation, 1);
        assert_eq!(
            w.ops.issue_candidate(id, "cand-b").unwrap_err().code,
            "delivery_candidate_exists"
        );
        assert_eq!(unacknowledged(&w), "credential_delivery_unacknowledged");
        let replaced = w.ops.replace_candidate(id, 1, "cand-b").unwrap();
        assert_eq!(replaced.generation, 2);
        assert_eq!(replaced.revoked, ["cand-a"]);
        assert_eq!(w.ops.replace_candidate(id, 1, "cand-b").unwrap(), replaced);
        let stale = |r: Result<Delivery, ApiError>| r.unwrap_err().code;
        assert_eq!(
            stale(w.ops.replace_candidate(id, 2, "cand-a")),
            "delivery_stale"
        );
        assert_eq!(
            stale(w.ops.acknowledge_delivery(id, 1, "cand-a")),
            "delivery_stale"
        );
        w.ops.acknowledge_delivery(id, 2, "cand-b").unwrap();
        w.ops.acknowledge_delivery(id, 2, "cand-b").unwrap();
        assert_eq!(
            stale(w.ops.replace_candidate(id, 2, "cand-c")),
            "delivery_stale"
        );
        w.ops.delivered(id).unwrap();
        // A lost write acknowledgement is resolved by the same call.
        let w = world();
        let id = &w.intent_for_t(KEY).operation_id;
        w.memory.fault(Op::Put, "delivery.json", Fault::After, 0, 1);
        assert_eq!(
            w.ops.issue_candidate(id, "cand-a").unwrap_err().code,
            "operation_indeterminate"
        );
        assert_eq!(w.ops.issue_candidate(id, "cand-a").unwrap().generation, 1);
    }

    fn proven(w: &World) -> (Intent, Proof) {
        let (intent, store) = serving(w);
        let clock = projection::ClockProof::for_test(50);
        let proof = prove(&w.ops, &store, &intent, &readiness(T), Some(&clock)).unwrap();
        (intent, proof)
    }

    fn route() -> Route {
        Route {
            lineage: LINEAGE,
            ..writer_route(T)
        }
    }

    /// A causal (pending-admission) proof validates bootstrap only: the
    /// route it would publish makes the tenant routed, where the writer
    /// needs a clock proof to serve, so activating on it would deliver a
    /// writer that answers 503. It is refused before any route write.
    #[test]
    fn a_causal_proof_never_activates_a_route() {
        let w = world();
        let (intent, store) = serving(&w);
        let op = intent.operation_id.clone();
        let echo = Readiness {
            served: Served::for_test(&format!("writer-{T}.internal"), 1).pending_for_test(&op, 2),
            projection_generation: 2,
            ..readiness(T)
        };
        let causal = prove(&w.ops, &store, &intent, &echo, None).unwrap();
        let guards = Guards::new(w.memory.clone(), TARGET);
        w.ops.issue_candidate(&op, "aaaaaaaaaaaa").unwrap();
        w.ops.acknowledge_delivery(&op, 1, "aaaaaaaaaaaa").unwrap();
        let delivered = w.ops.delivered(&op).unwrap();
        let error = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route(),
            &causal,
            &delivered,
            NOW,
            || Ok(NOW),
        )
        .unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "serving_freshness_unproven"
            )
        );
        assert!(w.objects.read().unwrap().0.record_for(T).is_none());
    }

    const READY_ENV: &str = "blue-1.westus2.azurecontainerapps.io";

    fn validator_grant() -> CandidateGrant {
        CandidateGrant {
            name: "initial".into(),
            operations: vec!["read".into()],
            graphs: None,
            expires_unix_ms: NOW + 1_000_000,
        }
    }

    /// The world, its serving create with its published (unacknowledged)
    /// validator candidate, and the bound writer app's ID and its
    /// internal-only ARM readback.
    fn ready_world() -> (World, Intent, AuthorityStore, String, Value) {
        let w = world();
        let (intent, store) = serving(&w);
        publish_candidate(&w.ops, &w.objects, &intent, &validator_grant(), NOW).unwrap();
        let (id, readback) = ready_app(&intent);
        (w, intent, store, id, readback)
    }

    fn ready_app(intent: &Intent) -> (String, Value) {
        let name = aca::bound_app_name(&intent.operation_id, "writer").unwrap();
        let id = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg/providers/Microsoft.App/containerApps/{name}"
        );
        let readback = serde_json::json!({
            "id": id,
            "properties": {"configuration": {"ingress": {
                "external": false, "fqdn": format!("{name}.internal.{READY_ENV}"),
                "allowInsecure": false
            }}}
        });
        (id, readback)
    }

    fn ready_publisher(w: &World) -> projection::Publisher {
        projection::Publisher::new(
            Objects::new(w.memory.clone(), CONTROL),
            w.memory.clone(),
            "control/projection-t.json",
            10_000,
        )
        .unwrap()
    }

    /// `ready_create` against a writer answering `answer(op, published)`
    /// at its `/ready`, where `published` is the projection generation the
    /// composition published before the fetch.
    fn ready_with(
        w: &World,
        intent: &Intent,
        store: &AuthorityStore,
        id: &str,
        readback: &Value,
        answer: impl FnOnce(&str, u64) -> Value,
    ) -> Result<(Proof, Route), ApiError> {
        let validator = current_validator(w, intent);
        ready_as(w, intent, store, id, readback, &validator, answer)
    }

    fn current_validator(w: &World, intent: &Intent) -> String {
        w.ops
            .delivery(&intent.operation_id)
            .unwrap()
            .unwrap()
            .credential_id
    }

    fn ready_as(
        w: &World,
        intent: &Intent,
        store: &AuthorityStore,
        id: &str,
        readback: &Value,
        validator: &str,
        answer: impl FnOnce(&str, u64) -> Value,
    ) -> Result<(Proof, Route), ApiError> {
        ready_signed(
            w,
            intent,
            store,
            id,
            readback,
            validator,
            answer,
            None,
            |_, _| panic!("an unsigned readiness never presents an envelope"),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn ready_signed(
        w: &World,
        intent: &Intent,
        store: &AuthorityStore,
        id: &str,
        readback: &Value,
        validator: &str,
        answer: impl FnOnce(&str, u64) -> Value,
        validation: Option<&ValidatorSigner>,
        authenticated: impl FnOnce(&reqwest::Url, &str) -> Result<u16, String>,
    ) -> Result<(Proof, Route), ApiError> {
        let publisher = ready_publisher(w);
        let projection = std::cell::Cell::new(0);
        ready_create(
            &w.ops,
            store,
            intent,
            &publisher,
            &format!("backend-{T}"),
            validator,
            || NOW,
            id,
            |asked| {
                assert_eq!(asked, id);
                // Published before the writer is observed.
                assert!(w.memory.get("control/projection-t.json", 1 << 20).is_ok());
                projection.set(w.objects.read().unwrap().0.generation());
                Ok(Some(readback.clone()))
            },
            |url| {
                assert_eq!(
                    url.host_str(),
                    readback
                        .pointer("/properties/configuration/ingress/fqdn")
                        .and_then(Value::as_str)
                );
                Ok(answer(&intent.operation_id, projection.get()))
            },
            |_, _| Ok(Some(app(&ours(T), &sha(APP1.as_bytes()), &[false, true]))),
            |record| {
                assert_eq!(record.head.as_ref().unwrap().manifest_sha256, MANIFEST);
                Ok(MANIFEST.into())
            },
            None,
            validation,
            authenticated,
            None,
            |_, _| panic!("a plaintext create observes no install"),
        )
    }

    fn echo(op: &str, generation: u64, minimum: u64) -> Value {
        serde_json::json!({"status":"ready","mode":"writer","epoch":1,
            "generation":generation,"minimum_generation":minimum,
            "admission":"pending","operation_id":op})
    }

    /// The production composition publishes this create's pending
    /// admission, then proves the writer's echo of it at the served FQDN
    /// for exactly the writer-only route; the proof is causal, so
    /// activation still refuses it and no route is written.
    #[test]
    fn ready_create_proves_the_echoed_pending_admission_and_never_activates() {
        let (w, intent, store, id, readback) = ready_world();
        let (proof, route) = ready_with(&w, &intent, &store, &id, &readback, |op, g| {
            assert!(g > 0);
            echo(op, g, g)
        })
        .unwrap();
        let name = id.rsplit('/').next().unwrap();
        assert_eq!(route.writer, format!("https://{name}.internal.{READY_ENV}"));
        assert_eq!(
            (route.reader.as_ref(), route.lineage, route.epoch),
            (None, LINEAGE, Some(1))
        );
        assert_eq!(route.read_routing, control_state::ReadRouting::WriterOnly);
        assert_eq!(proof.route_digest, control_state::route_digest(&route));
        let op = intent.operation_id.clone();
        let validator = current_validator(&w, &intent);
        w.ops.acknowledge_delivery(&op, 1, &validator).unwrap();
        let delivered = w.ops.delivered(&op).unwrap();
        let guards = Guards::new(w.memory.clone(), TARGET);
        let error = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route,
            &proof,
            &delivered,
            NOW,
            || Ok(NOW),
        )
        .unwrap_err();
        assert_eq!(error.code, "serving_freshness_unproven");
        assert!(w.objects.read().unwrap().0.record_for(T).is_none());
    }

    /// No echo, another operation's echo, an older generation or a verifier
    /// floor below the published generation proves nothing.
    #[test]
    fn ready_create_refuses_without_this_operations_fresh_echo_and_floor() {
        let other = "f".repeat(32);
        type Answer = fn(&str, u64, &str) -> Value;
        let cases: [(Answer, &str); 4] = [
            (
                |_, g, _| serde_json::json!({"status":"ready","mode":"writer","epoch":1,"generation":g,"minimum_generation":g}),
                "projection_freshness_unproven",
            ),
            (
                |_, g, other| echo(other, g, g),
                "projection_freshness_unproven",
            ),
            (
                |op, g, _| echo(op, g - 1, g),
                "projection_freshness_unproven",
            ),
            (|op, g, _| echo(op, g, g - 1), "readiness_unproven"),
        ];
        for (answer, code) in cases {
            let (w, intent, store, id, readback) = ready_world();
            let error = ready_with(&w, &intent, &store, &id, &readback, |op, g| {
                answer(op, g, &other)
            })
            .unwrap_err();
            assert_eq!(error.code, code);
            assert!(w.objects.read().unwrap().0.record_for(T).is_none());
        }
    }

    /// The pending admission names only this operation's current, published
    /// and live candidate: another ID, a replaced (revoked) candidate or a
    /// recorded but unpublished one is refused before any projection is
    /// written or the writer is asked.
    #[test]
    fn ready_create_refuses_a_validator_that_is_not_the_live_published_candidate() {
        let never = |_: &str, _: u64| -> Value { panic!("an unbound validator never asks") };
        let unwritten = |w: &World| w.memory.get("control/projection-t.json", 1 << 20).is_err();

        let (w, intent, store, id, readback) = ready_world();
        let error =
            ready_as(&w, &intent, &store, &id, &readback, "vvvvvvvvvvvv", never).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "validator_unbound")
        );
        assert!(unwritten(&w));

        let replaced = current_validator(&w, &intent);
        replace_published_candidate(&w.ops, &w.objects, &intent, 1, &validator_grant(), NOW)
            .unwrap();
        let error = ready_as(&w, &intent, &store, &id, &readback, &replaced, never).unwrap_err();
        assert_eq!(error.code, "validator_unbound");
        assert!(unwritten(&w));
        ready_with(&w, &intent, &store, &id, &readback, |op, g| echo(op, g, g)).unwrap();

        let w = world();
        let (intent, store) = serving(&w);
        let (id, readback) = ready_app(&intent);
        w.ops
            .issue_candidate(&intent.operation_id, "cccccccccccc")
            .unwrap();
        let error =
            ready_as(&w, &intent, &store, &id, &readback, "cccccccccccc", never).unwrap_err();
        assert_eq!(error.code, "validator_unbound");
        assert!(unwritten(&w));
    }

    fn validator_signer(kid: &str) -> ValidatorSigner {
        ValidatorSigner {
            signer: crate::server::principal_envelope::tests::signer(kid, 7),
            lifetime_ms: 30_000,
            required: true,
        }
    }

    /// The installer's completion is observed only through the validator's
    /// authenticated `GET /v1/collections` on the served writer, and only an
    /// exact completion on the seed's lineage is admitted; every other
    /// answer refuses `seed_install_unobserved`.
    #[test]
    fn install_observation_admits_only_the_exact_completion_on_the_seed_lineage() {
        use crate::server::principal_envelope::{Policy, Verifier};
        use base64::Engine;
        let kid = ValidatorSigner::kid_for(T);
        let validation = validator_signer(&kid);
        let mut grant = credentials::Grant::for_user(
            "validatorabc".into(),
            "v".into(),
            Some(T.into()),
            &[credentials::Op::Read],
            0x1234,
            u64::MAX / 2,
        );
        grant.api_credential = true;
        let served = Served::for_test("writer-t.internal", 1);
        let expected = b"exact completion".to_vec();
        let report = |completion: &[u8], lineage: u64| {
            json!({"seed_install": {
                "completion_base64": base64::prelude::BASE64_STANDARD.encode(completion),
                "database_lineage": lineage,
            }})
        };
        let observe = |answer: Result<(u16, Value), String>| {
            served.observe_install(
                &validation,
                &grant,
                &format!("backend-{T}"),
                3,
                NOW,
                &expected,
                7,
                |url, envelope| {
                    assert_eq!(url.as_str(), "https://writer-t.internal/v1/collections");
                    let verifier = Verifier::new(
                        vec![(kid.clone(), validation.signer.public_key())],
                        Policy {
                            audience: format!("backend-{T}"),
                            tenant: Some(T.into()),
                            skew_ms: 1_000,
                            max_lifetime_ms: 60_000,
                            minimum_generation: 3,
                        },
                    )
                    .unwrap();
                    assert_eq!(verifier.verify(envelope, NOW).unwrap().id, "validatorabc");
                    answer
                },
            )
        };

        observe(Ok((200, report(&expected, 7)))).unwrap();

        let mut edited = expected.clone();
        edited[0] ^= 1;
        let mut extended = expected.clone();
        extended.push(b'x');
        let mut no_lineage = report(&expected, 7);
        no_lineage["seed_install"]
            .as_object_mut()
            .unwrap()
            .remove("database_lineage");
        let refused = [
            Ok((200, json!({"lineage": 7}))),
            Ok((200, report(&edited, 7))),
            Ok((200, report(&extended, 7))),
            Ok((200, report(&expected[1..], 7))),
            Ok((200, report(&expected, 8))),
            Ok((200, no_lineage)),
            Ok((
                200,
                json!({"seed_install": {"completion_base64": "not base64!", "database_lineage": 7}}),
            )),
            Ok((200, report(&expected, 7)["seed_install"].clone())),
            Ok((401, Value::Null)),
            Ok((503, report(&expected, 7))),
            Err("unavailable".to_string()),
        ];
        for answer in refused {
            let shown = format!("{answer:?}");
            let error = observe(answer).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::SERVICE_UNAVAILABLE, "seed_install_unobserved"),
                "{shown}"
            );
        }
    }

    /// With the tenant's validator signer, readiness presents an envelope
    /// for exactly the live candidate at the served FQDN, verifiable by the
    /// writer's own verifier (tenant, audience, published generation), and
    /// only a 200 authenticates. Unsigned readiness stays unauthenticated,
    /// and a signer scoped to another tenant is refused before publishing.
    #[test]
    fn ready_create_authenticates_the_validator_at_the_served_writer() {
        use crate::server::principal_envelope::{Policy, Verifier};
        let kid = ValidatorSigner::kid_for(T);
        let validation = validator_signer(&kid);
        let (w, intent, store, id, readback) = ready_world();
        let validator = current_validator(&w, &intent);
        let published = std::cell::Cell::new(0);
        let (signed, _) = ready_signed(
            &w,
            &intent,
            &store,
            &id,
            &readback,
            &validator,
            |op, g| {
                published.set(g);
                echo(op, g, g)
            },
            Some(&validation),
            |url, envelope| {
                let name = id.rsplit('/').next().unwrap();
                assert_eq!(
                    url.as_str(),
                    format!("https://{name}.internal.{READY_ENV}/v1/collections")
                );
                let verifier = Verifier::new(
                    vec![(kid.clone(), validation.signer.public_key())],
                    Policy {
                        audience: format!("backend-{T}"),
                        tenant: Some(T.into()),
                        skew_ms: 1_000,
                        max_lifetime_ms: 60_000,
                        minimum_generation: published.get(),
                    },
                )
                .unwrap();
                let grant = verifier.verify(envelope, NOW).unwrap();
                assert_eq!(grant.id, validator);
                Ok(200)
            },
        )
        .unwrap();
        assert!(signed.authenticated);

        let (w, intent, store, id, readback) = ready_world();
        let (unsigned, _) =
            ready_with(&w, &intent, &store, &id, &readback, |op, g| echo(op, g, g)).unwrap();
        assert!(!unsigned.authenticated);
        assert_ne!(signed.digest, unsigned.digest);

        for answer in [Ok(401), Ok(503), Err("unavailable".to_string())] {
            let (w, intent, store, id, readback) = ready_world();
            let validator = current_validator(&w, &intent);
            let error = ready_signed(
                &w,
                &intent,
                &store,
                &id,
                &readback,
                &validator,
                |op, g| echo(op, g, g),
                Some(&validation),
                |_, _| answer,
            )
            .unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::SERVICE_UNAVAILABLE, "validator_unauthenticated")
            );
        }

        // The automatic signer the writer may not yet trust: a rejection
        // leaves the proof unauthenticated; only a 200 authenticates.
        let automatic = ValidatorSigner {
            required: false,
            ..validator_signer(&kid)
        };
        for (answer, authenticated) in [
            (Ok(401), false),
            (Err("unavailable".to_string()), false),
            (Ok(200), true),
        ] {
            let (w, intent, store, id, readback) = ready_world();
            let validator = current_validator(&w, &intent);
            let (proof, _) = ready_signed(
                &w,
                &intent,
                &store,
                &id,
                &readback,
                &validator,
                |op, g| echo(op, g, g),
                Some(&automatic),
                |_, _| answer.clone(),
            )
            .unwrap();
            assert_eq!(proof.authenticated, authenticated);
        }
        let (w, intent, store, id, readback) = ready_world();
        let validator = current_validator(&w, &intent);
        let foreign = ValidatorSigner {
            required: false,
            ..validator_signer(&ValidatorSigner::kid_for(OTHER))
        };
        let error = ready_signed(
            &w,
            &intent,
            &store,
            &id,
            &readback,
            &validator,
            |_, _| panic!("an unscoped signer never asks the writer"),
            Some(&foreign),
            |_, _| panic!("an unscoped signer never presents an envelope"),
        )
        .unwrap_err();
        assert_eq!(error.code, "validator_signer_unscoped");

        let (w, intent, store, id, readback) = ready_world();
        let validator = current_validator(&w, &intent);
        let foreign = validator_signer(&ValidatorSigner::kid_for(OTHER));
        let error = ready_signed(
            &w,
            &intent,
            &store,
            &id,
            &readback,
            &validator,
            |_, _| panic!("an unscoped signer never asks the writer"),
            Some(&foreign),
            |_, _| panic!("an unscoped signer never presents an envelope"),
        )
        .unwrap_err();
        assert_eq!(error.code, "validator_signer_unscoped");
        assert!(w.memory.get("control/projection-t.json", 1 << 20).is_err());
    }

    /// Even a clocked proof activates nothing unless the writer
    /// authenticated the validator.
    #[test]
    fn an_unauthenticated_proof_never_activates_a_route() {
        let w = world();
        let (intent, store) = serving(&w);
        let clock = projection::ClockProof::for_test(50);
        let unauthenticated = Readiness {
            authenticated: false,
            ..readiness(T)
        };
        let proof = prove(&w.ops, &store, &intent, &unauthenticated, Some(&clock)).unwrap();
        let op = intent.operation_id.clone();
        w.ops.issue_candidate(&op, "aaaaaaaaaaaa").unwrap();
        w.ops.acknowledge_delivery(&op, 1, "aaaaaaaaaaaa").unwrap();
        let delivered = w.ops.delivered(&op).unwrap();
        let guards = Guards::new(w.memory.clone(), TARGET);
        let error = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route(),
            &proof,
            &delivered,
            NOW,
            || Ok(NOW),
        )
        .unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "validator_signer_unproven")
        );
        assert!(w.objects.read().unwrap().0.record_for(T).is_none());
    }

    /// Only this operation's bound writer app is observed, and a routed
    /// tenant gets no pending admission at all.
    #[test]
    fn ready_create_refuses_an_unbound_writer_or_a_routed_tenant() {
        let (w, intent, store, id, readback) = ready_world();
        let foreign = id.replace(id.rsplit('/').next().unwrap(), "writer-0123456789abcdef");
        let error = ready_with(&w, &intent, &store, &foreign, &readback, |op, g| {
            echo(op, g, g)
        })
        .unwrap_err();
        assert_eq!(error.code, "writer_unbound");

        w.objects
            .update(NOW, |current| {
                Ok(current.clone().with_directory(vec![route()]))
            })
            .unwrap();
        let error = ready_with(&w, &intent, &store, &id, &readback, |_, _| {
            panic!("a routed tenant's writer is never asked")
        })
        .unwrap_err();
        assert_eq!(error.code, "projection_pending_unbound");
    }

    #[test]
    fn activation_requires_the_proven_route_and_revoked_candidates() {
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let id = &intent.operation_id;
        // `bbbbbbbbbbbb` stays live in the published view: replacing it is
        // not enough until the view confirms its revocation.
        w.ops.issue_candidate(id, "bbbbbbbbbbbb").unwrap();
        w.ops.replace_candidate(id, 1, "aaaaaaaaaaaa").unwrap();
        w.ops.acknowledge_delivery(id, 2, "aaaaaaaaaaaa").unwrap();
        let delivered = w.ops.delivered(id).unwrap();
        let activate = |route: &Route| {
            activate_create(
                &w.ops,
                &w.objects,
                &guards,
                &intent,
                route,
                &proof,
                &delivered,
                NOW,
                || Ok(NOW),
            )
        };
        for bad in [
            Route {
                lineage: 0x1234,
                ..route()
            },
            Route {
                epoch: Some(2),
                ..route()
            },
            Route {
                reader: Some("https://reader".into()),
                ..route()
            },
            Route {
                read_routing: control_state::ReadRouting::Readers,
                ..route()
            },
            Route {
                tenant: OTHER.into(),
                ..route()
            },
        ] {
            assert_eq!(activate(&bad).unwrap_err().code, "activation_route_invalid");
        }
        assert_eq!(
            activate(&route()).unwrap_err().code,
            "candidate_revocation_unconfirmed"
        );
        assert!(w.snapshot().record_for(T).is_none());
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::WriteEnabled
        );
    }

    #[test]
    fn unpublished_credential_blocks_activation() {
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let id = &intent.operation_id;
        // The production case for a new tenant (OD-004): acknowledged, but
        // not in the published view.
        w.ops.issue_candidate(id, "cccccccccccc").unwrap();
        w.ops.acknowledge_delivery(id, 1, "cccccccccccc").unwrap();
        let delivered = w.ops.delivered(id).unwrap();
        assert_eq!(
            activate_create(
                &w.ops,
                &w.objects,
                &guards,
                &intent,
                &route(),
                &proof,
                &delivered,
                NOW,
                || Ok(NOW),
            )
            .unwrap_err()
            .code,
            "credential_view_unpublished"
        );
        assert!(w.snapshot().record_for(T).is_none());
    }

    #[test]
    fn activation_refuses_a_live_bound_credential_the_operation_never_published() {
        // `aaaaaaaaaaaa` is live, bound to T and the seeded lineage, but an
        // admin import put it there, not this operation's candidate
        // publication: acknowledging its ID must not activate the create.
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let delivered = delivered_for(&w, &intent, "aaaaaaaaaaaa");
        assert_eq!(
            w.snapshot().live_credential("aaaaaaaaaaaa", NOW),
            Some((Some(T.to_owned()), LINEAGE))
        );
        let error = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route(),
            &proof,
            &delivered,
            NOW,
            || Ok(NOW),
        )
        .unwrap_err();
        assert_eq!(error.code, "credential_view_unpublished");
        assert!(w.snapshot().record_for(T).is_none());
        assert!(w.ops.terminal(&intent.operation_id).unwrap().is_none());
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::WriteEnabled
        );
    }

    /// The operation publishes its own candidate and the delivery of it is
    /// acknowledged: what activation requires.
    fn published_delivery(w: &World, intent: &Intent) -> (String, Delivered) {
        let grant = CandidateGrant {
            name: "initial".into(),
            operations: vec!["read".into()],
            graphs: None,
            expires_unix_ms: NOW + 1_000_000,
        };
        publish_candidate(&w.ops, &w.objects, intent, &grant, NOW).unwrap();
        let op = &intent.operation_id;
        let delivery = w.ops.delivery(op).unwrap().unwrap();
        w.ops
            .acknowledge_delivery(op, delivery.generation, &delivery.credential_id)
            .unwrap();
        (delivery.credential_id, w.ops.delivered(op).unwrap())
    }

    #[test]
    fn activation_publishes_the_writer_route_and_seals_succeeded() {
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let (_, delivered) = published_delivery(&w, &intent);
        let run = || {
            activate_create(
                &w.ops,
                &w.objects,
                &guards,
                &intent,
                &route(),
                &proof,
                &delivered,
                NOW,
                || Ok(NOW),
            )
        };
        let sealed = run().unwrap();
        let TerminalOutcome::Succeeded { receipt } = sealed.outcome() else {
            panic!("{:?}", sealed.outcome());
        };
        assert_eq!((receipt.lineage, receipt.epoch), (LINEAGE, 1));
        assert_eq!(receipt.proof_digest, proof.digest);
        let published = w.snapshot().record_for(T).unwrap().clone();
        assert_eq!(published, route());
        assert!(published.reader.is_none());
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::Released
        );
        assert_eq!(run().unwrap().digest(), sealed.digest());
    }

    // ------------------------------------- review corrections (a913ebbe)

    #[test]
    fn a_running_create_is_never_proven_by_presence_alone() {
        // Finding 1 (create path): the resource is there, but the recorded
        // operation still runs; settling `created` would let a later cleanup
        // delete it while the create can still act.
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Collide(app(
            &ours(T),
            &sha(APP1.as_bytes()),
            &[true],
        )));
        arm.polls(running(3));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert_eq!(steps(&w, &intent)[0].2, StepOutcome::Uncertain {});
        d.provision(&w.objects, &app_only()).unwrap();
        assert_eq!(steps(&w, &intent)[0].2, settled("created"));
    }

    #[test]
    fn cleanup_waits_until_a_running_create_can_no_longer_act() {
        // Finding 1 (cleanup path).
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Pending("arm-op-slow"));
        arm.polls(running(3));
        d.provision(&w.objects, &app_only()).unwrap_err();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.effect(&arm.calls()[0]);
        arm.polls(running(3));
        assert_eq!(
            d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert!(arm.get(APP1).is_some());
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // Once the create is terminal, cleanup deletes it.
        d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
            .unwrap();
        assert!(arm.get(APP1).is_none());
        w.ops.release(&w.objects, &intent, NOW).unwrap();
    }

    #[test]
    fn cleanup_does_not_delete_an_unproven_create_without_an_operation_id() {
        // Finding 1: a lost dispatch has no operation to wait for, so its
        // resource cannot be shown to be finished; it is never deleted.
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Unknown);
        d.provision(&w.objects, &app_only()).unwrap_err();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.effect(&arm.calls()[0]);
        assert_eq!(
            d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        assert_eq!(arm.count(&Verb::Delete), 0);
    }

    #[test]
    fn a_refused_dispatch_never_records_a_create() {
        // Finding 2: the port refused, so this operation created nothing,
        // even though a matching resource of the same tenant now exists.
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        let exact = app(&ours(T), &sha(APP1.as_bytes()), &[true]);
        arm.script(Begin::RefuseAfter("AlreadyExists", exact.clone()));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "cloud_action_failed"
        );
        assert_eq!(steps(&w, &intent)[0].2, settled("failed:AlreadyExists"));
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        d.cleanup(&w.objects, &Guards::new(w.memory.clone(), TARGET))
            .unwrap();
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert_eq!(arm.get(APP1), Some(exact));
        w.ops.release(&w.objects, &intent, NOW).unwrap();
    }

    fn delivered_for(w: &World, intent: &Intent, id: &str) -> Delivered {
        let op = &intent.operation_id;
        w.ops.issue_candidate(op, id).unwrap();
        w.ops.acknowledge_delivery(op, 1, id).unwrap();
        w.ops.delivered(op).unwrap()
    }

    #[test]
    fn activation_refuses_a_route_substituted_after_readiness() {
        // Finding 3.
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let delivered = delivered_for(&w, &intent, "aaaaaaaaaaaa");
        for substituted in [
            Route {
                writer: "https://attacker.invalid".into(),
                ..route()
            },
            Route {
                audience: "other-audience".into(),
                ..route()
            },
            Route {
                binding_generation: route().binding_generation + 1,
                ..route()
            },
        ] {
            let error = activate_create(
                &w.ops,
                &w.objects,
                &guards,
                &intent,
                &substituted,
                &proof,
                &delivered,
                NOW,
                || Ok(NOW),
            )
            .unwrap_err();
            assert_eq!(error.code, "activation_route_invalid");
        }
        assert!(w.snapshot().record_for(T).is_none());
    }

    #[test]
    fn create_activation_rechecks_a_credential_revoked_during_the_route_cas() {
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let (credential, delivered) = published_delivery(&w, &intent);
        let admin = Objects::new(w.memory.clone(), CONTROL);
        w.memory.hook(Op::Put, CONTROL, move || {
            admin
                .apply(NOW, &Edit::Revoke(credential.clone()), None, None)
                .unwrap();
        });
        let result = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route(),
            &proof,
            &delivered,
            NOW,
            || Ok(NOW),
        );
        assert_eq!(result.unwrap_err().code, "credential_view_unpublished");
        assert!(w.snapshot().record_for(T).is_none());
        assert!(w.ops.terminal(&intent.operation_id).unwrap().is_none());
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::WriteEnabled
        );
    }

    #[test]
    fn create_activation_observes_the_clock_again_after_a_route_write_conflict() {
        use std::sync::atomic::{AtomicU64, Ordering};

        const EXPIRY: u64 = NOW + 1_000;
        for (retry_time, expected_error) in [
            (EXPIRY - 1, None),
            (EXPIRY, Some("credential_view_unpublished")),
            (NOW - 1, Some("activation_clock_regressed")),
        ] {
            let w = world();
            let (intent, proof) = proven(&w);
            let guards = Guards::new(w.memory.clone(), TARGET);
            let grant = CandidateGrant {
                name: "initial".into(),
                operations: vec!["read".into()],
                graphs: None,
                expires_unix_ms: EXPIRY,
            };
            publish_candidate(&w.ops, &w.objects, &intent, &grant, NOW).unwrap();
            let op = &intent.operation_id;
            let delivery = w.ops.delivery(op).unwrap().unwrap();
            w.ops
                .acknowledge_delivery(op, delivery.generation, &delivery.credential_id)
                .unwrap();
            let delivered = w.ops.delivered(op).unwrap();
            let clock = Arc::new(AtomicU64::new(NOW));
            let during_write = clock.clone();
            let admin = Objects::new(w.memory.clone(), CONTROL);
            w.memory.hook(Op::Put, CONTROL, move || {
                admin.apply(NOW, &Edit::Directory, None, None).unwrap();
                during_write.store(retry_time, Ordering::SeqCst);
            });
            let result = activate_create(
                &w.ops,
                &w.objects,
                &guards,
                &intent,
                &route(),
                &proof,
                &delivered,
                NOW,
                || Ok(clock.load(Ordering::SeqCst)),
            );
            if let Some(error) = expected_error {
                assert_eq!(result.unwrap_err().code, error);
                assert!(w.snapshot().record_for(T).is_none());
                assert!(w.ops.terminal(op).unwrap().is_none());
                assert_eq!(
                    guards.current().unwrap().unwrap().state,
                    guard::State::WriteEnabled
                );
            } else {
                assert!(matches!(
                    result.unwrap().outcome(),
                    TerminalOutcome::Succeeded { .. }
                ));
                assert_eq!(w.snapshot().record_for(T), Some(&route()));
            }
        }
    }

    #[test]
    fn a_committed_activation_is_recovered_after_a_crash_before_the_seal() {
        // Finding 4: the route CAS committed, then the worker crashed. A
        // rerun whose readiness digest changed (a later checkpoint) and whose
        // credential is no longer published still finishes from the receipt.
        let w = world();
        let (intent, proof) = proven(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let committed =
            activate(&w.ops, &w.objects, &intent, &route(), &proof.digest, NOW).unwrap();
        let later = Proof {
            digest: "e".repeat(64),
            ..proof
        };
        let unpublished = delivered_for(&w, &intent, "cccccccccccc");
        let sealed = activate_create(
            &w.ops,
            &w.objects,
            &guards,
            &intent,
            &route(),
            &later,
            &unpublished,
            NOW,
            || panic!("receipt recovery must not depend on a fresh credential check"),
        )
        .unwrap();
        assert_eq!(
            sealed.outcome(),
            &TerminalOutcome::Succeeded { receipt: committed }
        );
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::Released
        );
    }

    #[test]
    fn a_cancelled_retirement_releases_its_guard_and_keeps_the_route() {
        // Finding 5: the guard was held, then cancellation won the route CAS
        // (modelled by a failed CAS followed by the cancel).
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let route = w.snapshot().record_for(T).cloned();
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
        d.retire(&w.objects, &guards, NOW).unwrap_err();
        assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        // The seal waits for the guard to be reconciled.
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "operation_cancelled"
        );
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            guard::State::Released
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
        assert_eq!(w.snapshot().record_for(T).cloned(), route);
        assert_eq!(arm.count(&Verb::Stop), 0);
    }

    #[test]
    fn a_retirement_cancelled_before_it_started_never_holds_the_guard() {
        // Finding 5: cancellation is noticed before the hold.
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "operation_cancelled"
        );
        assert!(
            guards
                .current()
                .unwrap()
                .is_none_or(|g| g.operation_id != intent.operation_id)
        );
        w.ops.release(&w.objects, &intent, NOW).unwrap();
    }

    fn retirement_keyed(w: &World, key: &str, expected_receipt: &str) -> Intent {
        w.ops
            .accept(
                ADMIN,
                key,
                &Payload::Retire {
                    tenant_id: T.into(),
                    expected_receipt: expected_receipt.into(),
                    reason: "offboarded".into(),
                    data_disposition: DataDisposition::Retain,
                },
                &[],
                NOW,
            )
            .unwrap()
            .intent
    }

    #[test]
    fn a_retirement_after_a_cancelled_one_verifies_the_original_receipt() {
        // Finding 6.
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let first = retirement_keyed(&w, "retire-1", &receipt);
        let d = driver(&w, &arm, &first);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        request_cancel(&w.ops, &w.objects, &first, NOW).unwrap();
        d.retire(&w.objects, &guards, NOW).unwrap_err();
        w.ops.release(&w.objects, &first, NOW).unwrap();
        // An unrelated receipt is still refused.
        let wrong = retirement_keyed(&w, "retire-2", &sha(b"receipt"));
        assert_eq!(
            driver(&w, &arm, &wrong)
                .reserve_retirement(&w.objects, NOW)
                .unwrap_err()
                .code,
            "retirement_receipt_mismatch"
        );
        let second = retirement_keyed(&w, "retire-3", &receipt);
        let d = driver(&w, &arm, &second);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        assert!(w.snapshot().record_for(T).is_none());
    }

    /// ITEM-011 crash boundary: retirement A journals its receipt check but
    /// crashes before settling it, and is then cancelled while it holds no
    /// slot (withdrawn). Once another retirement has moved the tenant's
    /// anchor, A's check can never be redone, so its seal waited on that
    /// read-only step forever (`cleanup_pending`). Cleanup abandons it with
    /// no cloud effect, guard write or slot change, and A seals cancelled.
    #[test]
    fn a_withdrawn_retirement_with_an_unsettled_check_is_cleaned_up_and_sealed() {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let a = retirement_keyed(&w, "retire-a", &receipt);
        let da = driver(&w, &arm, &a);
        // The plan step is recorded; settling it is lost.
        w.memory.fault(Op::Put, "journal.json", Fault::Before, 1, 1);
        da.reserve_retirement(&w.objects, NOW).unwrap_err();
        assert_eq!(
            steps(&w, &a),
            [(
                "control/receipt".to_owned(),
                "verify".to_owned(),
                StepOutcome::Uncertain {}
            )]
        );
        // Cancelled while it holds no slot: withdrawn, not yet sealable.
        request_cancel(&w.ops, &w.objects, &a, NOW).unwrap();
        assert!(w.snapshot().withdrawn(T, &a.operation_id));
        assert_eq!(
            w.ops.release(&w.objects, &a, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // Another retirement completes, so A's check can never be redone.
        let guards = Guards::new(w.memory.clone(), TARGET);
        let b = retirement_keyed(&w, "retire-b", &receipt);
        let db = driver(&w, &arm, &b);
        db.reserve_retirement(&w.objects, NOW).unwrap();
        db.retire(&w.objects, &guards, NOW).unwrap();
        assert!(da.reserve_retirement(&w.objects, NOW).is_err());
        assert_eq!(steps(&w, &a)[0].2, StepOutcome::Uncertain {});
        let (slot, guard, calls) = (
            w.snapshot().lifecycle(T).cloned(),
            guards.current().unwrap(),
            arm.calls().len(),
        );
        da.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(steps(&w, &a)[0].2, settled("abandoned"));
        assert_eq!(
            w.ops.release(&w.objects, &a, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
        // Nothing else moved: B's release, its held guard, no cloud call.
        assert_eq!(w.snapshot().lifecycle(T).cloned(), slot);
        assert_eq!(guards.current().unwrap(), guard);
        assert_eq!(arm.calls().len(), calls);
        assert!(w.snapshot().record_for(T).is_none());
        // Sealed: A can never reserve or act afterwards.
        assert_eq!(
            da.reserve_retirement(&w.objects, NOW).unwrap_err().code,
            "operation_terminal"
        );
    }

    // ------------------------------- review corrections, round 2 (f047bb9a)

    #[test]
    fn a_running_create_is_not_settled_by_a_foreign_owner_readback() {
        // A: a foreign resource at the name is no proof the recorded create
        // can no longer act; the cancelled seal waits for a terminal poll.
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        arm.script(Begin::Collide(app(&ours(OTHER), "x", &[true])));
        arm.polls(running(3));
        assert_eq!(
            d.provision(&w.objects, &app_only()).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert_eq!(steps(&w, &intent)[0].2, StepOutcome::Uncertain {});
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        let guards = Guards::new(w.memory.clone(), TARGET);
        arm.polls(running(3));
        assert_eq!(
            d.cleanup(&w.objects, &guards).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // A terminal failure settles the conflict (never `created`).
        arm.polls([Ok(Poll::Failed("Conflict".into()))]);
        d.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(steps(&w, &intent)[0].2, settled("conflict"));
        assert_eq!(arm.count(&Verb::Delete), 0);
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    #[test]
    fn a_running_delete_is_not_settled_by_an_absent_readback() {
        // A: the delete's effect is visible, but its operation still runs.
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.provision(&w.objects, &app_only()).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.script(Begin::ApplyRunning("arm-op-delete"));
        arm.polls(running(3));
        assert_eq!(
            d.cleanup(&w.objects, &guards).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert!(arm.get(APP1).is_none());
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        d.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(steps(&w, &intent)[1].2, settled("deleted"));
        assert_eq!(arm.count(&Verb::Delete), 1);
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    #[test]
    fn a_failed_delete_is_never_success_even_when_the_app_is_gone() {
        let w = world();
        let arm = arm_with_env();
        let intent = reserved(&w);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.provision(&w.objects, &app_only()).unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.script(Begin::ApplyRunning("arm-op-delete"));
        arm.polls([Ok(Poll::Failed("InternalError".into()))]);
        assert_eq!(
            d.cleanup(&w.objects, &guards).unwrap_err().code,
            "cloud_action_failed"
        );
        assert_eq!(steps(&w, &intent)[1].2, settled("failed:InternalError"));
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
    }

    #[test]
    fn a_running_stop_is_not_settled_by_an_inactive_readback() {
        // A: the reservation is not released while the stop can still act.
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        let guards = Guards::new(w.memory.clone(), TARGET);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        arm.script(Begin::ApplyRunning("arm-op-stop"));
        arm.polls(running(3));
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "cloud_outcome_unknown"
        );
        assert_eq!(
            arm.get(APP1).unwrap(),
            app(&ours(T), &sha(APP1.as_bytes()), &[false])
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        assert!(matches!(
            w.snapshot().lifecycle(T).unwrap().slot,
            Slot::Reserved { .. }
        ));
        let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
        assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        assert_eq!(arm.count(&Verb::Stop), 1);
    }

    /// A parked guard write: name, bytes and its condition's etag (`None` for
    /// create-only).
    type Parked = (String, Vec<u8>, Option<String>);

    /// Delegates to `Memory`, except that guard writes can be parked: the
    /// caller sees an unknown outcome and the conditional write lands only
    /// when the test calls [`Delayed::land`].
    struct Delayed {
        inner: Arc<Memory>,
        park: Mutex<usize>,
        parked: Mutex<Vec<Parked>>,
    }

    impl Delayed {
        fn new(inner: Arc<Memory>) -> Arc<Self> {
            Arc::new(Self {
                inner,
                park: Mutex::new(0),
                parked: Mutex::new(Vec::new()),
            })
        }

        fn park_next(&self, writes: usize) {
            *self.park.lock().unwrap() = writes;
        }

        /// Lands every parked write, in order, with its original condition.
        fn land(&self) -> Vec<Result<String, StoreError>> {
            let parked = std::mem::take(&mut *self.parked.lock().unwrap());
            parked
                .into_iter()
                .map(|(name, bytes, etag)| {
                    let cond = match &etag {
                        Some(etag) => Cond::Match(etag),
                        None => Cond::Create,
                    };
                    self.inner.put(&name, &bytes, cond)
                })
                .collect()
        }
    }

    impl ObjectStore for Delayed {
        fn get(
            &self,
            name: &str,
            max: u64,
        ) -> Result<crate::server::cloud_backup::Blob, StoreError> {
            self.inner.get(name, max)
        }

        fn download(
            &self,
            name: &str,
            out: &mut dyn std::io::Write,
            max: u64,
        ) -> Result<u64, StoreError> {
            self.inner.download(name, out, max)
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            let mut park = self.park.lock().unwrap();
            if *park > 0 && name.ends_with(guard::OBJECT) {
                *park -= 1;
                let etag = match cond {
                    Cond::Match(etag) => Some(etag.to_owned()),
                    Cond::Create => None,
                };
                self.parked
                    .lock()
                    .unwrap()
                    .push((name.into(), bytes.to_vec(), etag));
                return Err(StoreError::Unknown("parked".into()));
            }
            drop(park);
            self.inner.put(name, bytes, cond)
        }

        fn put_file(
            &self,
            name: &str,
            path: &std::path::Path,
            cond: Cond<'_>,
        ) -> Result<String, StoreError> {
            self.inner.put_file(name, path, cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            self.inner.delete(name)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            self.inner.list(prefix)
        }
    }

    /// Parks the retirement's conditional hold, cancels it, and runs the
    /// cleanup; then lands the delayed hold. No late `held` may survive.
    fn delayed_hold_after_cancel(predecessor: Option<&str>) {
        let w = world();
        let arm = MockArm::default();
        let (_, receipt) = activated(&w, &arm);
        let store = Delayed::new(w.memory.clone());
        let guards = Guards::new(store.clone(), TARGET);
        if let Some(predecessor) = predecessor {
            guards.hold(T, predecessor).unwrap();
            guards.release(T, predecessor).unwrap();
        }
        let before = guards.current().unwrap();
        let intent = retirement(&w, &receipt);
        let d = driver(&w, &arm, &intent);
        d.reserve_retirement(&w.objects, NOW).unwrap();
        store.park_next(1);
        assert_eq!(
            d.retire(&w.objects, &guards, NOW).unwrap_err().code,
            "lifecycle_guard_indeterminate"
        );
        // The hold has not landed yet: the guard reads as before.
        assert_eq!(guards.current().unwrap(), before);
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        // A fencing write whose own outcome is unknown proves nothing: the
        // seal stays blocked.
        store.park_next(1);
        assert!(d.cleanup(&w.objects, &guards).is_err());
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        d.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
        // The delayed conditional writes land only now; each is fenced.
        for landed in store.land() {
            assert_eq!(landed, Err(StoreError::Conflict));
        }
        let after = guards.current().unwrap().unwrap();
        assert_eq!(after.state, guard::State::Released);
        assert!(guards.check_transfer().is_ok());
        assert!(w.snapshot().record_for(T).is_some());
    }

    #[test]
    fn a_delayed_hold_cannot_land_after_cleanup_when_no_guard_existed() {
        delayed_hold_after_cancel(None);
    }

    #[test]
    fn a_delayed_hold_cannot_land_after_cleanup_over_a_released_predecessor() {
        delayed_hold_after_cancel(Some("fedcba9876543210fedcba9876543210"));
    }

    // ------------------------------- review corrections, round 3 (277c6f77)

    #[test]
    fn an_overlapping_cleanup_cannot_settle_a_running_delete_as_absent() {
        // A: cleanup A finds no delete step and pauses before its readback;
        // cleanup B of the same attempt records and dispatches the delete,
        // whose effect is visible while it still runs. A's later record
        // reconciles B's step: absence is no proof, only a terminal poll is.
        let w = Arc::new(world());
        let arm = Arc::new(arm_with_env());
        let intent = reserved(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        driver(&w, &arm, &intent)
            .provision(&w.objects, &app_only())
            .unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        let (bw, barm, bintent) = (w.clone(), arm.clone(), intent.clone());
        arm.on_read(move || {
            let guards = Guards::new(bw.memory.clone(), TARGET);
            barm.script(Begin::ApplyRunning("arm-op-delete"));
            barm.polls(running(3));
            assert_eq!(
                driver(&bw, &barm, &bintent)
                    .cleanup(&bw.objects, &guards)
                    .unwrap_err()
                    .code,
                "cloud_outcome_unknown"
            );
            assert!(barm.get(APP1).is_none());
        });
        arm.polls(running(3));
        assert_eq!(
            driver(&w, &arm, &intent)
                .cleanup(&w.objects, &guards)
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        assert_eq!(steps(&w, &intent)[1].2, StepOutcome::Uncertain {});
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        // Only the terminal poll of B's recorded operation settles it.
        driver(&w, &arm, &intent)
            .cleanup(&w.objects, &guards)
            .unwrap();
        assert_eq!(steps(&w, &intent)[1].2, settled("deleted"));
        assert_eq!(arm.count(&Verb::Delete), 1);
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    #[test]
    fn an_overlapping_cleanup_accepts_a_delete_another_executor_settled() {
        // A: when B settles its delete in between, A's record finds it
        // settled and reports B's outcome (never a separate absence).
        let w = Arc::new(world());
        let arm = Arc::new(arm_with_env());
        let intent = reserved(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        driver(&w, &arm, &intent)
            .provision(&w.objects, &app_only())
            .unwrap();
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        let (bw, barm, bintent) = (w.clone(), arm.clone(), intent.clone());
        arm.on_read(move || {
            let guards = Guards::new(bw.memory.clone(), TARGET);
            driver(&bw, &barm, &bintent)
                .cleanup(&bw.objects, &guards)
                .unwrap();
        });
        driver(&w, &arm, &intent)
            .cleanup(&w.objects, &guards)
            .unwrap();
        assert_eq!(steps(&w, &intent)[1].2, settled("deleted"));
        assert_eq!(arm.count(&Verb::Delete), 1);
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    #[test]
    fn an_overlapping_create_never_adopts_or_settles_another_executors_create() {
        // A (audit): provision A finds no create step and pauses before its
        // pre-dispatch readback; B dispatches the create, still running. A
        // refuses without settling anything, and the cancelled seal waits
        // for B's recorded operation.
        let w = Arc::new(world());
        let arm = Arc::new(arm_with_env());
        let intent = reserved(&w);
        let guards = Guards::new(w.memory.clone(), TARGET);
        let (bw, barm, bintent) = (w.clone(), arm.clone(), intent.clone());
        arm.on_read(move || {
            barm.script(Begin::ApplyRunning("arm-op-create"));
            barm.polls(running(3));
            assert_eq!(
                driver(&bw, &barm, &bintent)
                    .provision(&bw.objects, &app_only())
                    .unwrap_err()
                    .code,
                "cloud_outcome_unknown"
            );
        });
        assert!(
            driver(&w, &arm, &intent)
                .provision(&w.objects, &app_only())
                .is_err()
        );
        assert_eq!(steps(&w, &intent)[0].2, StepOutcome::Uncertain {});
        assert_eq!(
            arm.count(&Verb::Put {
                config_digest: sha(APP1.as_bytes())
            }),
            1
        );
        request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
        arm.polls(running(3));
        assert_eq!(
            driver(&w, &arm, &intent)
                .cleanup(&w.objects, &guards)
                .unwrap_err()
                .code,
            "cloud_outcome_unknown"
        );
        assert_eq!(
            w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        driver(&w, &arm, &intent)
            .cleanup(&w.objects, &guards)
            .unwrap();
        assert_eq!(steps(&w, &intent)[0].2, settled("created"));
        assert!(arm.get(APP1).is_none());
        w.ops.release(&w.objects, &intent, NOW).unwrap();
    }

    /// Cancels, cleans up and seals retirement `a` as a second executor of
    /// the same attempt, then runs successor retirement B through a hold,
    /// a cancellation and its cleanup. Returns B's operation ID.
    fn cancel_a_then_cycle_b(w: &World, arm: &MockArm, a: &Intent, receipt: &str) -> String {
        let guards = Guards::new(w.memory.clone(), TARGET);
        request_cancel(&w.ops, &w.objects, a, NOW).unwrap();
        driver(w, arm, a).cleanup(&w.objects, &guards).unwrap();
        assert_eq!(
            w.ops.release(&w.objects, a, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
        let b = retirement_keyed(w, "retire-b", receipt);
        let db = driver(w, arm, &b);
        db.reserve_retirement(&w.objects, NOW).unwrap();
        w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
        db.retire(&w.objects, &guards, NOW).unwrap_err();
        let held = guards.current().unwrap().unwrap();
        assert_eq!(
            (held.operation_id.as_str(), held.state),
            (b.operation_id.as_str(), guard::State::Held)
        );
        request_cancel(&w.ops, &w.objects, &b, NOW).unwrap();
        db.cleanup(&w.objects, &guards).unwrap();
        assert_eq!(
            w.ops.release(&w.objects, &b, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
        b.operation_id
    }

    /// B: retirement A journals its hold and pauses at `pause` (just before
    /// its guard read, or just before its conditional guard write). A
    /// second executor of A cancels, fences and seals it; successor B holds
    /// and is cancelled and cleaned up. When A resumes it must not acquire
    /// B's (or any later) guard version.
    fn late_hold_after_successor(pause: Op) {
        let w = Arc::new(world());
        let arm = Arc::new(MockArm::default());
        let (_, receipt) = activated(&w, &arm);
        let a = retirement_keyed(&w, "retire-a", &receipt);
        let guards = Guards::new(w.memory.clone(), TARGET);
        driver(&w, &arm, &a)
            .reserve_retirement(&w.objects, NOW)
            .unwrap();
        let route = w.snapshot().record_for(T).cloned();
        let b = Arc::new(Mutex::new(String::new()));
        let (hw, harm, ha, hb) = (w.clone(), arm.clone(), a.clone(), b.clone());
        w.memory.hook(pause, guard::OBJECT, move || {
            *hb.lock().unwrap() = cancel_a_then_cycle_b(&hw, &harm, &ha, &receipt);
        });
        assert!(
            driver(&w, &arm, &a)
                .retire(&w.objects, &guards, NOW)
                .is_err()
        );
        let after = guards.current().unwrap().unwrap();
        assert_eq!(
            (after.operation_id.as_str(), after.state),
            (b.lock().unwrap().as_str(), guard::State::Released)
        );
        assert!(guards.check_transfer().is_ok());
        assert_eq!(w.snapshot().record_for(T).cloned(), route);
        // A stays terminal: a rerun cannot hold either.
        let _ = driver(&w, &arm, &a).retire(&w.objects, &guards, NOW);
        assert_eq!(guards.current().unwrap().unwrap(), after);
        assert!(guards.check_transfer().is_ok());
        assert_eq!(arm.count(&Verb::Stop), 0);
    }

    #[test]
    fn a_hold_paused_before_its_guard_read_cannot_acquire_a_successor_version() {
        late_hold_after_successor(Op::Get);
    }

    #[test]
    fn a_hold_paused_before_its_guard_write_cannot_acquire_a_successor_version() {
        late_hold_after_successor(Op::Put);
    }

    #[test]
    fn a_hold_interrupted_before_binding_resumes_or_is_fenced() {
        // B: a crash after the hold was journaled but before its version
        // was bound; a retry binds and holds, a cancellation fences it.
        for cancel in [false, true] {
            let w = world();
            let arm = MockArm::default();
            let (_, receipt) = activated(&w, &arm);
            let intent = retirement(&w, &receipt);
            let d = driver(&w, &arm, &intent);
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            w.memory.fault(Op::Get, guard::OBJECT, Fault::Refuse, 0, 1);
            assert_eq!(
                d.retire(&w.objects, &guards, NOW).unwrap_err().code,
                "lifecycle_guard_unavailable"
            );
            assert!(guards.current().unwrap().is_none());
            if cancel {
                request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
                d.cleanup(&w.objects, &guards).unwrap();
                w.ops.release(&w.objects, &intent, NOW).unwrap();
                assert!(guards.check_transfer().is_ok());
                assert!(w.snapshot().record_for(T).is_some());
            } else {
                let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
                assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
                assert_eq!(guards.current().unwrap().unwrap().state, guard::State::Held);
            }
        }
    }

    #[test]
    fn an_unknown_hold_write_is_retried_against_its_bound_version() {
        // B: the hold landed but its acknowledgement was lost; a retry
        // recognises its own hold, and a retry of an unapplied write reuses
        // the bound version (never a refreshed one).
        for fault in [Fault::After, Fault::Before] {
            let w = world();
            let arm = MockArm::default();
            let (_, receipt) = activated(&w, &arm);
            let intent = retirement(&w, &receipt);
            let d = driver(&w, &arm, &intent);
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            w.memory.fault(Op::Put, guard::OBJECT, fault, 0, 1);
            assert_eq!(
                d.retire(&w.objects, &guards, NOW).unwrap_err().code,
                "lifecycle_guard_indeterminate"
            );
            let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
            let held = guards.current().unwrap().unwrap();
            assert_eq!(
                (held.operation_id.as_str(), held.state),
                (intent.operation_id.as_str(), guard::State::Held)
            );
        }
    }

    // ----------------------------------------------------------- EPIC-005

    mod epic_005 {
        //! design-tenant-provisioning EPIC-005 (ITEM-012/013) over the same
        //! scripted ARM port, local fixtures and test-only proofs.
        use super::*;
        use crate::server::authority::{Phase, Record as Authority};
        use crate::server::cloud_backup::{MAX_PINS, PinKind};
        use crate::server::control_state::ReadRouting;
        use aca::{FleetObservation, PinScope, ReplicaStatus, ReplicaStopped};

        /// A strict ID: the ITEM-012 reader contract admits no other.
        const READER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/g/providers/Microsoft.App/containerApps/r1";
        const READER_STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/g/providers/Microsoft.App/managedEnvironments/e/storages/reader-data";
        const ENDPOINT: &str = "https://reader-t.internal";
        const RPROFILE: &[u8] = br#"{"reader":"profile"}"#;
        const RULE: &[u8] = br#"{"scale":"rule"}"#;
        const HEAD: &str = "20260101T000000Z-0123456789abcdef";
        const BASE: &str = "20251231T000000Z-fedcba9876543210";

        fn present(min_replicas: u32, max_replicas: u32) -> Fleet {
            Fleet::Present {
                min_replicas,
                max_replicas,
                reader_profile: sha(RPROFILE),
                scaling_rule: sha(RULE),
                read_routing: ReadRouting::WriterOnly,
            }
        }

        fn readers_for(w: &World, tenant: &str, key: &str, fleet: Fleet) -> Intent {
            let contents = match fleet {
                Fleet::Present { .. } => vec![RPROFILE.to_vec(), RULE.to_vec()],
                Fleet::Absent {} => Vec::new(),
            };
            let payload = Payload::SetReaders {
                tenant_id: tenant.into(),
                fleet,
            };
            w.ops
                .accept(ADMIN, key, &payload, &contents, NOW)
                .unwrap()
                .intent
        }

        fn readers(w: &World, key: &str, fleet: Fleet) -> Intent {
            readers_for(w, T, key, fleet)
        }

        fn reader_app(config: &str) -> Preflighted {
            ready(vec![Desired {
                resource: READER.into(),
                config_digest: sha(config.as_bytes()),
                app: true,
                ownership: Ownership::Owned,
            }])
        }

        fn authority(head: &str, epoch: u64) -> Authority {
            Authority {
                schema: "vlite.writer-authority/1".into(),
                installation_id: "install".into(),
                scope_id: "scope".into(),
                lineage: format!("{:016x}", 0x1234u64),
                writer_id: Some("a".repeat(32)),
                epoch,
                revision: "b".repeat(32),
                phase: Phase::Serving,
                base: None,
                head: Some(HeadRef {
                    epoch,
                    set_id: head.into(),
                    manifest_sha256: "c".repeat(64),
                    index_sha256: None,
                    sequence: 1,
                    chain_sha256: "d".repeat(64),
                }),
                claimed_unix_ms: Some(NOW),
                binding: None,
                writer_profile: None,
                maintenance: None,
                planned: None,
            }
        }

        fn replica(name: &str) -> ReplicaStatus {
            ReplicaStatus {
                replica: name.into(),
                app: READER.into(),
                revision: "r0".into(),
                set_id: HEAD.into(),
                applied_sequence: 1,
                lineage: 0x1234,
                binding_generation: 3,
                epoch: 1,
                age_ms: 100,
                bound_ms: 1_000,
                failed: false,
            }
        }

        fn fleet(replicas: usize) -> FleetObservation {
            fleet_at(replicas, "r0")
        }

        /// `replicas` replicas serving the reader app's revision `revision`
        /// (r0 once created, r{n} after the n-th in-place update).
        fn fleet_at(replicas: usize, revision: &str) -> FleetObservation {
            FleetObservation::for_test(
                authority(HEAD, 1),
                (0..replicas)
                    .map(|i| ReplicaStatus {
                        revision: revision.into(),
                        ..replica(&format!("replica-{i}"))
                    })
                    .collect(),
            )
        }

        /// This tenant's reader replica `name`, proven stopped at NOW.
        fn stopped(name: &str) -> ReplicaStopped {
            ReplicaStopped::for_test(T, READER, name, NOW)
        }

        fn route(w: &World) -> Route {
            w.snapshot().record_for(T).unwrap().clone()
        }

        fn digest(w: &World) -> String {
            crate::server::control_state::route_digest(&route(w))
        }

        fn held_receipt(w: &World) -> bool {
            matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Reserved {
                    receipt: Some(_),
                    ..
                })
            )
        }

        fn receipt_of(sealed: &Sealed) -> String {
            match sealed.outcome() {
                TerminalOutcome::Succeeded { receipt } => admin::receipt_digest(receipt),
                other => panic!("not succeeded: {other:?}"),
            }
        }

        fn add(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            config: &str,
            observed: &FleetObservation,
        ) -> Result<Sealed, ApiError> {
            let d = driver(w, arm, intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW)?;
            d.set_readers(
                &w.objects,
                Some(&reader_app(config)),
                Some(&PinScope::for_test()),
                Some(observed),
                NOW,
            )
        }

        /// The writer activated (EPIC-004), then a first reader fleet
        /// (1..=2) added: the activation's and the readers' receipts.
        fn with_reader(w: &World, arm: &MockArm) -> (String, String) {
            let (_, activation) = activated(w, arm);
            let intent = readers(w, "readers-1", present(1, 2));
            let sealed = add(w, arm, &intent, "v1", &fleet(1)).unwrap();
            (activation, receipt_of(&sealed))
        }

        /// The route keeps the writer's identity and stays writer-only.
        fn assert_writer_unchanged(w: &World, reader: Option<&str>) {
            let route = route(w);
            let writer = writer_route(T);
            assert_eq!(
                (
                    &route.writer,
                    route.lineage,
                    route.epoch,
                    route.binding_generation
                ),
                (
                    &writer.writer,
                    writer.lineage,
                    writer.epoch,
                    writer.binding_generation
                )
            );
            assert_eq!(route.reader.as_deref(), reader);
            assert_eq!(route.read_routing, ReadRouting::WriterOnly);
        }

        fn writer_calls(arm: &MockArm) -> usize {
            arm.calls().iter().filter(|c| c.resource == APP1).count()
        }

        // ----------------------------------------------------- ITEM-012

        #[test]
        fn a_first_reader_is_created_privately_and_its_endpoint_published_writer_only() {
            let w = world();
            let arm = MockArm::default();
            let (_, activation) = activated(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-1", present(1, 2));
            let sealed = add(&w, &arm, &intent, "v1", &fleet(2)).unwrap();
            assert_ne!(receipt_of(&sealed), activation);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            assert_ne!(digest(&w), before);
            // Only the reader app was created; the writer app is untouched.
            assert_eq!(writer_calls(&arm), 1);
            let reader_puts: Vec<_> = arm
                .calls()
                .into_iter()
                .filter(|c| c.resource == READER)
                .collect();
            assert_eq!(reader_puts.len(), 1);
            assert!(matches!(reader_puts[0].verb, Verb::Put { .. }));
            assert!(steps(&w, &intent).contains(&(
                format!("fleet/{READER}"),
                "eligible".into(),
                settled("eligible")
            )));
            assert!(matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Released { .. })
            ));
            // A retry returns the same sealed outcome with no new effect.
            let calls = arm.calls().len();
            let again = add(&w, &arm, &intent, "v1", &fleet(2)).unwrap_err();
            assert_eq!(again.code, "operation_terminal");
            assert_eq!(arm.calls().len(), calls);
        }

        #[test]
        fn a_same_endpoint_scale_updates_the_reader_in_place_and_keeps_the_route() {
            let w = world();
            let arm = MockArm::default();
            let (_, first) = with_reader(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-2", present(2, 4));
            let sealed = add(&w, &arm, &intent, "v2", &fleet_at(3, "r1")).unwrap();
            assert_ne!(receipt_of(&sealed), first);
            assert_eq!(digest(&w), before);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            assert_eq!(arm.count(&update), 1);
            assert_eq!(
                arm.calls()
                    .iter()
                    .filter(|c| matches!(c.verb, Verb::Put { .. }))
                    .count(),
                2,
                "the writer and the first reader only"
            );
            assert_eq!(arm.get(READER).unwrap().config_digest, sha(b"v2"));
            assert_eq!(writer_calls(&arm), 1);
        }

        #[test]
        fn reader_routing_and_endpoint_changes_are_refused_before_any_effect() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let calls = arm.calls().len();
            let routed = readers(
                &w,
                "routed",
                Fleet::Present {
                    min_replicas: 1,
                    max_replicas: 2,
                    reader_profile: sha(RPROFILE),
                    scaling_rule: sha(RULE),
                    read_routing: ReadRouting::Readers,
                },
            );
            let refused = driver(&w, &arm, &routed)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "reader_routing_unqualified");
            let moved = readers(&w, "moved", present(1, 2));
            let refused = driver(&w, &arm, &moved)
                .reserve_readers(&w.objects, Some("https://elsewhere.internal"), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "reader_endpoint_changed");
            let unnamed = readers(&w, "unnamed", present(1, 2));
            assert!(
                driver(&w, &arm, &unnamed)
                    .reserve_readers(&w.objects, None, NOW)
                    .is_err()
            );
            let absent = readers(&w, "absent", Fleet::Absent {});
            assert!(
                driver(&w, &arm, &absent)
                    .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                    .is_err()
            );
            assert_eq!(arm.calls().len(), calls);
            assert!(matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Released { .. })
            ));
        }

        #[test]
        fn a_route_not_published_by_a_sealed_lifecycle_operation_is_unanchored() {
            let w = world();
            let intent = readers_for(&w, OTHER, "other", present(1, 2));
            let arm = MockArm::default();
            let refused = driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "readers_unanchored");
            assert!(w.snapshot().lifecycle(OTHER).is_none());
        }

        /// DD-009 decision 28 (`aca` arm 1): a slot a transfer released
        /// anchors no later change. The activated tenant's slot is
        /// rewritten raw as released by a sealed `Transferred` operation: a
        /// reader change of the tenant refuses (`readers_unanchored`)
        /// before any cloud call, as after a retirement.
        #[test]
        fn dd009_a_slot_a_transfer_released_anchors_nothing() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let operation_id = "e".repeat(32);
            let terminal = Terminal {
                schema: SCHEMA.to_owned(),
                operation_id: operation_id.clone(),
                tenant_id: T.to_owned(),
                request_digest: "f".repeat(64),
                outcome: TerminalOutcome::Transferred {
                    transfer_receipt: "a".repeat(64),
                },
                sealed_unix_ms: NOW,
            };
            let bytes = serde_json::to_vec(&terminal).unwrap();
            w.memory.set_raw(
                &format!("{PREFIX}/operations/{operation_id}/terminal.json"),
                &bytes,
            );
            let mut state: Value = serde_json::from_slice(&w.memory.raw(CONTROL).unwrap()).unwrap();
            for entry in state["lifecycle"].as_array_mut().unwrap() {
                if entry["tenant"] == T {
                    entry["slot"] = json!({
                        "state": "released",
                        "operation_id": operation_id,
                        "terminal_digest": sha(&bytes),
                    });
                }
            }
            w.memory
                .set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
            let intent = readers(&w, "readers-after-transfer", present(1, 2));
            let calls = arm.calls().len();
            let refused = driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "readers_unanchored");
            assert_eq!(arm.calls().len(), calls, "no cloud call");
            assert!(matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Released { operation_id: held, .. }) if *held == operation_id
            ));
        }

        /// ITEM-011 withdrawn cleanup, reader variant: a reader change whose
        /// plan check was never settled, withdrawn by a cancel, cannot redo
        /// the check once the tenant is retired (unanchored). Cleanup
        /// abandons it with no effect, and the change seals cancelled.
        #[test]
        fn a_withdrawn_reader_change_with_an_unsettled_check_is_cleaned_up_and_sealed() {
            let w = world();
            let arm = MockArm::default();
            let (_, receipt) = activated(&w, &arm);
            let a = readers(&w, "readers-a", present(1, 2));
            let da = driver(&w, &arm, &a);
            w.memory.fault(Op::Put, "journal.json", Fault::Before, 1, 1);
            da.reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap_err();
            assert_eq!(steps(&w, &a)[0].2, StepOutcome::Uncertain {});
            request_cancel(&w.ops, &w.objects, &a, NOW).unwrap();
            assert!(w.snapshot().withdrawn(T, &a.operation_id));
            assert_eq!(
                w.ops.release(&w.objects, &a, NOW).unwrap_err().code,
                "cleanup_pending"
            );
            let guards = Guards::new(w.memory.clone(), TARGET);
            let b = retirement_keyed(&w, "retire-b", &receipt);
            let db = driver(&w, &arm, &b);
            db.reserve_retirement(&w.objects, NOW).unwrap();
            db.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(
                da.reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                    .unwrap_err()
                    .code,
                "readers_unanchored"
            );
            let (slot, guard, calls) = (
                w.snapshot().lifecycle(T).cloned(),
                guards.current().unwrap(),
                arm.calls().len(),
            );
            da.cleanup(&w.objects, &guards).unwrap();
            assert_eq!(steps(&w, &a)[0].2, settled("abandoned"));
            assert_eq!(
                w.ops.release(&w.objects, &a, NOW).unwrap().outcome(),
                &TerminalOutcome::Cancelled
            );
            assert_eq!(w.snapshot().lifecycle(T).cloned(), slot);
            assert_eq!(guards.current().unwrap(), guard);
            assert_eq!(arm.calls().len(), calls);
            assert!(w.snapshot().record_for(T).is_none());
        }

        #[test]
        fn missing_pin_scope_profile_or_observation_is_refused_and_never_published() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let calls = arm.calls().len();
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let profile = reader_app("v1");
            let scope = PinScope::for_test();
            let observed = fleet(1);
            let refused = d
                .set_readers(&w.objects, Some(&profile), None, Some(&observed), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "pin_scope_unproven");
            assert_eq!(refused.status, axum::http::StatusCode::CONFLICT);
            assert_eq!(arm.calls().len(), calls, "no ARM call without pin scope");
            let refused = d
                .set_readers(&w.objects, None, Some(&scope), Some(&observed), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "profile_unsupported");
            assert_eq!(arm.calls().len(), calls);
            let refused = d
                .set_readers(&w.objects, Some(&profile), Some(&scope), None, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "fleet_observation_unavailable");
            assert_eq!(digest(&w), before);
            assert!(!held_receipt(&w));
            // The created reader stays this operation's; a later proof finishes.
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&observed),
                NOW,
            )
            .unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        /// The owned reader app's template in a [`parsed_reader`] document.
        fn reader_template(profile: &mut Value) -> &mut Value {
            &mut profile["resources"][0]["body"]["properties"]["template"]
        }

        /// A parsed, fully preflighted reader profile owning READER, after
        /// `change` (ITEM-012); preflight itself never inspects storage.
        fn parsed_reader(change: impl FnOnce(&mut Value)) -> Preflighted {
            let mut profile = json!({"resources": [{"id": READER, "ownership": "owned", "body": {
                "location": "westus2",
                "properties": {
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {
                        "containers": [{
                            "name": "vlite",
                            "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000",
                            "resources": {"cpu": 0.25, "memory": "0.5Gi"}
                        }],
                        "scale": {"minReplicas": 1, "maxReplicas": 2}
                    }
                }
            }}]});
            change(&mut profile);
            aca::preflight(
                Profile::parse(&serde_json::to_vec(&profile).unwrap()).unwrap(),
                Some(&Qualification::for_test()),
                Some(&QuotaProof::for_test(PEAK)),
                Some(&BudgetApproval::for_test()),
            )
            .unwrap()
        }

        #[test]
        fn a_reader_profile_with_storage_or_a_mount_is_refused_before_any_arm_call() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let calls = arm.calls().len();
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (scope, observed) = (PinScope::for_test(), fleet(1));
            let refused: [Preflighted; 3] = [
                parsed_reader(|p| {
                    p["resources"].as_array_mut().unwrap().push(json!({
                        "id": READER_STORAGE,
                        "ownership": "verified",
                        "body": {"properties": {"azureFile": {"accountName": "a", "shareName": "s", "accessMode": "ReadOnly"}}}
                    }));
                }),
                parsed_reader(|p| {
                    reader_template(p)["volumes"] = json!([{"name": "data", "storageType": "AzureFile", "storageName": "reader-data"}]);
                }),
                parsed_reader(|p| {
                    reader_template(p)["containers"][0]["volumeMounts"] =
                        json!([{"volumeName": "data", "mountPath": "/data"}]);
                }),
            ];
            for profile in &refused {
                let error = d
                    .set_readers(
                        &w.objects,
                        Some(profile),
                        Some(&scope),
                        Some(&observed),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(
                    (error.status, error.code),
                    (
                        axum::http::StatusCode::BAD_REQUEST,
                        "reader_profile_invalid"
                    )
                );
                assert_eq!(
                    arm.calls().len(),
                    calls,
                    "no ARM call for a refused reader profile"
                );
                assert_eq!(digest(&w), before);
                assert!(!held_receipt(&w));
            }
            // The same change with a storage-free profile then completes.
            let accepted = parsed_reader(|_| {});
            d.set_readers(
                &w.objects,
                Some(&accepted),
                Some(&scope),
                Some(&observed),
                NOW,
            )
            .unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        /// `resource` as the port now reports it, with or without actual
        /// volumes or mounts (ITEM-012 readback; the digest cannot see them).
        fn mount(arm: &MockArm, resource: &str, mounts: bool) {
            let mut found = arm.get(resource).unwrap();
            found.mounts = mounts;
            arm.put(resource, found);
        }

        /// No reader endpoint or receipt was published.
        fn unpublished(w: &World, before: &str) {
            assert_eq!(digest(w), before);
            assert!(!held_receipt(w));
        }

        #[test]
        fn a_live_reader_app_with_out_of_band_mounts_is_never_updated() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            mount(&arm, READER, true);
            let before = digest(&w);
            let calls = arm.calls().len();
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope, observed) =
                (reader_app("v2"), PinScope::for_test(), fleet_at(3, "r1"));
            let set = || {
                d.set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&observed),
                    NOW,
                )
            };
            for _ in 0..2 {
                assert_eq!(set().unwrap_err().code, "reader_storage_unproven");
                assert_eq!(arm.calls().len(), calls, "no update of a mounted reader");
                unpublished(&w, &before);
            }
            // Once the live app is storage-free the same change completes.
            mount(&arm, READER, false);
            receipt_of(&set().unwrap());
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn mounts_appearing_by_the_update_readback_leave_it_unsettled_and_unpublished() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            // The update lands, but the app it leaves behind mounts storage.
            let mut found = app(&ours(T), &sha(b"v2"), &[false, true]);
            found.mounts = true;
            arm.script(Begin::Collide(found));
            let (profile, scope, observed) =
                (reader_app("v2"), PinScope::for_test(), fleet_at(3, "r1"));
            let set = || {
                d.set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&observed),
                    NOW,
                )
            };
            assert_eq!(set().unwrap_err().code, "reader_storage_unproven");
            assert!(
                !steps(&w, &intent)
                    .iter()
                    .any(|(_, op, outcome)| op == "update-app" && *outcome == settled("updated"))
            );
            // ITEM-013: the endpoint was withdrawn before the update.
            assert_writer_unchanged(&w, None);
            assert!(!held_receipt(&w));
            // A retry reconciles the same dispatch (no second update) and
            // still refuses while the mounts remain.
            assert_eq!(set().unwrap_err().code, "reader_storage_unproven");
            assert_writer_unchanged(&w, None);
            assert!(!held_receipt(&w));
            mount(&arm, READER, false);
            receipt_of(&set().unwrap());
            assert_eq!(digest(&w), before);
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            assert_eq!(arm.count(&update), 1);
        }

        #[test]
        fn mounts_on_a_created_reader_block_eligibility_and_publication() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v1"), PinScope::for_test());
            let set = |observed: Option<&FleetObservation>| {
                d.set_readers(&w.objects, Some(&profile), Some(&scope), observed, NOW)
            };
            // The create settles; no observation yet.
            assert_eq!(set(None).unwrap_err().code, "fleet_observation_unavailable");
            let calls = arm.calls().len();
            mount(&arm, READER, true);
            let observed = fleet(1);
            assert_eq!(
                set(Some(&observed)).unwrap_err().code,
                "reader_storage_unproven"
            );
            assert_eq!(arm.calls().len(), calls);
            unpublished(&w, &before);
            mount(&arm, READER, false);
            receipt_of(&set(Some(&observed)).unwrap());
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn a_verified_app_must_actually_be_storage_free_for_a_reader() {
            const SIDE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/g/providers/Microsoft.App/containerApps/side";
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let calls = arm.calls().len();
            let mut side = app("someone-else", &sha(SIDE.as_bytes()), &[true]);
            side.owner = None;
            side.mounts = true;
            arm.put(SIDE, side.clone());
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let profile = ready(vec![
                Desired {
                    resource: READER.into(),
                    config_digest: sha(b"v1"),
                    app: true,
                    ownership: Ownership::Owned,
                },
                desired(SIDE, true, Ownership::Verified),
            ]);
            let (scope, observed) = (PinScope::for_test(), fleet(1));
            let set = || {
                d.set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&observed),
                    NOW,
                )
            };
            // Its declared subset matches, so it verifies; the readback refuses.
            assert_eq!(set().unwrap_err().code, "reader_storage_unproven");
            // An unreadable revision inventory is unproven too.
            side.mounts = false;
            side.revisions = Revisions::Incomplete;
            arm.put(SIDE, side.clone());
            assert_eq!(set().unwrap_err().code, "reader_storage_unproven");
            // Gone since it verified, or unreadable: refused, never assumed.
            arm.resources.lock().unwrap().remove(SIDE);
            assert_eq!(set().unwrap_err().code, "prerequisite_missing");
            arm.put(SIDE, side.clone());
            *arm.read_fails.lock().unwrap() = true;
            assert_eq!(set().unwrap_err().code, "cloud_outcome_unknown");
            *arm.read_fails.lock().unwrap() = false;
            assert_eq!(
                arm.calls().len(),
                calls,
                "no ARM effect for an unproven reader"
            );
            unpublished(&w, &before);
            side.revisions = Revisions::Complete(vec![]);
            arm.put(SIDE, side);
            receipt_of(&set().unwrap());
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn mounts_never_block_reader_removal_or_writer_resources() {
            // A verified writer prerequisite may mount: no blanket check.
            let w = world();
            let arm = arm_with_env();
            mount(&arm, ENV, true);
            let intent = reserved(&w);
            driver(&w, &arm, &intent)
                .provision(&w.objects, &standard())
                .unwrap();
            // Nor is the writer app checked by a reader change.
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            mount(&arm, APP1, true);
            let first = readers(&w, "readers-1", present(1, 2));
            add(&w, &arm, &first, "v1", &fleet(1)).unwrap();
            // A mounted reader is still removed: endpoint first, then stop.
            mount(&arm, READER, true);
            let off = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &off);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            receipt_of(&d.set_readers(&w.objects, None, None, None, NOW).unwrap());
            assert_writer_unchanged(&w, None);
            assert_eq!(arm.count(&Verb::Stop), 1);
        }

        #[test]
        fn reader_profile_scale_must_match_the_accepted_fleet_before_any_arm_call() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let intent = readers(&w, "reader-scale-mismatch", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let snapshot = digest(&w);
            let calls = arm.calls().len();
            let (scope, observed) = (PinScope::for_test(), fleet(1));
            for scale in [
                json!({"minReplicas": 0, "maxReplicas": 2}),
                json!({"maxReplicas": 2}),
                json!({"minReplicas": 1, "maxReplicas": 3}),
                json!({"minReplicas": "1", "maxReplicas": 2}),
            ] {
                let profile = parsed_reader(|p| reader_template(p)["scale"] = scale);
                let error = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        Some(&observed),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(error.code, "reader_profile_invalid");
                assert_eq!(arm.calls().len(), calls);
                assert_eq!(digest(&w), snapshot);
                assert!(!held_receipt(&w));
            }
        }

        #[test]
        fn ineligible_fleets_never_publish_the_endpoint_or_a_receipt() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v1"), PinScope::for_test());
            let with = |edit: &dyn Fn(&mut ReplicaStatus)| {
                let mut one = replica("replica-0");
                edit(&mut one);
                FleetObservation::for_test(authority(HEAD, 1), vec![one])
            };
            let mut recovering = authority(HEAD, 1);
            recovering.phase = Phase::Recovering;
            recovering.head = None;
            let mut advanced = authority(HEAD, 1);
            let head = advanced.head.as_mut().unwrap();
            head.index_sha256 = Some("e".repeat(64));
            head.sequence += 1;
            let cases = [
                (
                    FleetObservation::for_test(recovering, vec![replica("replica-0")]),
                    "reader_base_transition",
                ),
                (
                    FleetObservation::for_test(authority(HEAD, 2), vec![replica("replica-0")]),
                    "replica_ineligible",
                ),
                // A replica still on a frozen base / replaced head.
                (with(&|r| r.set_id = BASE.into()), "replica_ineligible"),
                // A checkpoint can advance without replacing the set.
                (
                    FleetObservation::for_test(advanced, vec![replica("replica-0")]),
                    "replica_ineligible",
                ),
                (with(&|r| r.applied_sequence += 1), "replica_ineligible"),
                (with(&|r| r.lineage = 0x99), "replica_ineligible"),
                (with(&|r| r.binding_generation = 4), "replica_ineligible"),
                (with(&|r| r.epoch = 2), "replica_ineligible"),
                (with(&|r| r.age_ms = 1_001), "replica_ineligible"),
                (with(&|r| r.bound_ms = 0), "replica_ineligible"),
                (with(&|r| r.failed = true), "replica_ineligible"),
                // A replica of another app (the writer's) or of a revision
                // that is not the reader app's single active one.
                (with(&|r| r.app = APP1.into()), "replica_ineligible"),
                (with(&|r| r.revision = "r1".into()), "replica_ineligible"),
                (
                    FleetObservation::for_test(
                        authority(HEAD, 1),
                        vec![replica("replica-0"), replica("replica-0")],
                    ),
                    "replica_identity_conflict",
                ),
                (fleet(0), "reader_fleet_below_min"),
                (fleet(3), "reader_fleet_not_reduced"),
            ];
            for (observed, code) in cases {
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        Some(&observed),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, code);
                assert_eq!(digest(&w), before, "{code}");
                assert!(!held_receipt(&w), "{code}");
            }
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&fleet(2)),
                NOW,
            )
            .unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        // ----------------------------------------------------- ITEM-013

        /// After an in-place update, only replicas of the reader app's new
        /// single active revision count.
        #[test]
        fn replicas_still_on_the_replaced_revision_are_not_eligible() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(1, 2));
            // The update made r1 the single active revision; r0 replicas
            // are the replaced configuration.
            let refused = add(&w, &arm, &intent, "v2", &fleet_at(1, "r0")).unwrap_err();
            assert_eq!(refused.code, "replica_ineligible");
            assert!(!held_receipt(&w));
            add(&w, &arm, &intent, "v2", &fleet_at(1, "r1")).unwrap();
        }

        // ------------- ITEM-013: withdraw the endpoint before an in-place
        // update (a scale-in among them) until the reduced fleet is proven

        /// The first reader fleet (1..=2), then a reserved scale-in to 1..=1
        /// at the same endpoint: the intent and the published route digest.
        fn reserved_scale_in(w: &World, arm: &MockArm, key: &str) -> (Intent, String) {
            with_reader(w, arm);
            let published = digest(w);
            let intent = readers(w, key, present(1, 1));
            driver(w, arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap();
            (intent, published)
        }

        fn apply_scale(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            observed: Option<&FleetObservation>,
        ) -> Result<Sealed, ApiError> {
            driver(w, arm, intent).set_readers(
                &w.objects,
                Some(&reader_app("v1")),
                Some(&PinScope::for_test()),
                observed,
                NOW,
            )
        }

        fn updates(arm: &MockArm) -> usize {
            arm.calls()
                .iter()
                .filter(|c| matches!(c.verb, Verb::Update { .. }))
                .count()
        }

        fn slot_unsealed(w: &World) -> bool {
            matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Reserved {
                    receipt: None,
                    cancellation_requested: false,
                    ..
                })
            )
        }

        /// A Present reduction withdraws the reader endpoint (writer-only
        /// route) before its in-place update is dispatched, keeps it
        /// withdrawn while the reduced fleet is unverified or unobserved,
        /// and republishes it only with the receipt once the reduced fleet
        /// is proven. Reader routing stays disabled (`WriterOnly`)
        /// throughout: this is not reader-routing qualification.
        #[test]
        fn a_present_scale_in_withdraws_the_endpoint_before_dispatching_its_update() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let writer_before = writer_calls(&arm);
            let at_dispatch = Arc::new(Mutex::new(None));
            let (bw, seen) = (w.clone(), at_dispatch.clone());
            arm.on_begin(move || {
                *seen.lock().unwrap() = Some(bw.snapshot().record_for(T).unwrap().reader.clone());
            });
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(2, "r1"))).unwrap_err();
            assert_eq!(refused.code, "reader_fleet_not_reduced");
            assert_eq!(
                *at_dispatch.lock().unwrap(),
                Some(None),
                "the endpoint left the route before the update was dispatched"
            );
            assert_eq!(updates(&arm), 1);
            assert_writer_unchanged(&w, None);
            assert_ne!(digest(&w), published);
            assert!(slot_unsealed(&w));
            // Unobserved: still withdrawn, nothing resent.
            let refused = apply_scale(&w, &arm, &intent, None).unwrap_err();
            assert_eq!(refused.code, "fleet_observation_unavailable");
            assert_writer_unchanged(&w, None);
            // Proven reduced: the endpoint returns with the receipt.
            let sealed = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap();
            receipt_of(&sealed);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1, "the update is dispatched once");
            assert_eq!(
                writer_calls(&arm),
                writer_before,
                "the writer is never touched"
            );
        }

        /// Cancels, cleans up and seals `intent`: the cancelled seal.
        fn cancel_and_seal(w: &World, arm: &MockArm, intent: &Intent) -> Sealed {
            request_cancel(&w.ops, &w.objects, intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            driver(w, arm, intent).cleanup(&w.objects, &guards).unwrap();
            let sealed = w.ops.release(&w.objects, intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            sealed
        }

        /// The route is the published one with its endpoint withdrawn.
        fn assert_withdrawn(w: &World, published: &str) {
            assert_writer_unchanged(w, None);
            let restored = Route {
                reader: Some(ENDPOINT.into()),
                ..route(w)
            };
            assert_eq!(
                crate::server::control_state::route_digest(&restored),
                published
            );
        }

        /// ITEM-013 recovery: the next same-endpoint change after a cancelled
        /// withdrawn update anchors on the withdrawn route, keeps it withdrawn
        /// while the fleet is unproven, and republishes the published route
        /// only with its receipt. Another endpoint is refused.
        fn recovers_through_the_next_change(
            w: &World,
            arm: &MockArm,
            published: &str,
            revision: &str,
        ) {
            let moved = readers(w, "other-endpoint", present(1, 1));
            assert_eq!(
                driver(w, arm, &moved)
                    .reserve_readers(&w.objects, Some("https://other-t.internal"), NOW)
                    .unwrap_err()
                    .code,
                "reader_endpoint_changed"
            );
            let next = readers(w, "scale-in-again", present(1, 1));
            driver(w, arm, &next)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap();
            let refused = apply_scale(w, arm, &next, Some(&fleet_at(2, revision))).unwrap_err();
            assert_eq!(refused.code, "reader_fleet_not_reduced");
            assert_withdrawn(w, published);
            let sealed = apply_scale(w, arm, &next, Some(&fleet_at(1, revision))).unwrap();
            receipt_of(&sealed);
            assert_writer_unchanged(w, Some(ENDPOINT));
            assert_eq!(digest(w), published);
        }

        /// ITEM-013 recovery: a withdrawn reduction whose update was refused
        /// (no effect) or failed (terminal) is cancelled without restoring
        /// the endpoint and without resending; the cancelled seal leaves the
        /// route withdrawn, and the next change recovers it with a proof.
        #[test]
        fn a_failed_scale_in_update_is_cancelled_with_the_endpoint_still_withdrawn() {
            for (key, begin, polls) in [
                ("refused", Begin::Refused("Conflict"), vec![]),
                (
                    "failed",
                    Begin::Pending("arm-op-update"),
                    vec![Ok(Poll::Failed("ProvisioningFailed".into()))],
                ),
            ] {
                let w = world();
                let arm = MockArm::default();
                let (intent, published) = reserved_scale_in(&w, &arm, key);
                let writer_before = writer_calls(&arm);
                arm.script(begin);
                arm.polls(polls);
                for _ in 0..2 {
                    let refused =
                        apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
                    assert_eq!(refused.code, "cloud_action_failed", "{key}");
                    assert_withdrawn(&w, &published);
                    assert!(slot_unsealed(&w), "{key}");
                }
                cancel_and_seal(&w, &arm, &intent);
                assert_withdrawn(&w, &published);
                // A cancelled change never resumes or restores the endpoint:
                // a replay returns the cancelled seal.
                let replay = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap();
                assert_eq!(replay.outcome(), &TerminalOutcome::Cancelled, "{key}");
                assert_withdrawn(&w, &published);
                assert_eq!(updates(&arm), 1, "{key}: never resent");
                assert_eq!(arm.count(&Verb::Delete), 0, "{key}: nothing rolled back");
                assert_eq!(writer_calls(&arm), writer_before, "{key}");
                recovers_through_the_next_change(&w, &arm, &published, "r1");
                assert_eq!(updates(&arm), 2, "{key}");
            }
        }

        /// The cancel is judged at the control-state CAS: a cancel racing a
        /// stale or concurrent route write retries on the fresh state, and
        /// one refused there leaves the operation held (unit-tested in
        /// control_state). Here: a cancel after the withdrawal wins over
        /// the publication, which is then refused with nothing republished.
        #[test]
        fn a_cancel_after_the_withdrawal_wins_over_the_publication() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let (bw, bintent) = (w.clone(), intent.clone());
            arm.on_begin(move || {
                request_cancel(&bw.ops, &bw.objects, &bintent, NOW).unwrap();
            });
            // The update was already sent; only its proof is refused.
            apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap_err();
            assert_eq!(updates(&arm), 1);
            assert_withdrawn(&w, &published);
            assert!(!held_receipt(&w));
            let guards = Guards::new(w.memory.clone(), TARGET);
            driver(&w, &arm, &intent)
                .cleanup(&w.objects, &guards)
                .unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert_withdrawn(&w, &published);
        }

        /// A retirement after a cancelled withdrawn update names the latest
        /// sealed receipt, removes exactly the withdrawn route and stops
        /// every app the tenant owns.
        #[test]
        fn a_tenant_retires_after_a_cancelled_withdrawn_update() {
            let w = world();
            let arm = MockArm::default();
            let (_, latest) = with_reader(&w, &arm);
            let published = digest(&w);
            let intent = readers(&w, "scale-in", present(1, 1));
            driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap();
            arm.script(Begin::Refused("Conflict"));
            apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
            cancel_and_seal(&w, &arm, &intent);
            assert_withdrawn(&w, &published);
            let retire = retire_with(&w, "retire-t", &latest);
            let d = driver(&w, &arm, &retire);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
            assert!(w.snapshot().record_for(T).is_none());
            assert_eq!(arm.count(&Verb::Stop), 2);
            assert_eq!(updates(&arm), 1);
        }

        /// A cancelled retirement of the withdrawn route keeps it withdrawn
        /// and anchors the next change through both cancels.
        #[test]
        fn a_cancelled_retirement_of_a_withdrawn_route_keeps_it_withdrawn() {
            let w = world();
            let arm = MockArm::default();
            let (_, latest) = with_reader(&w, &arm);
            let published = digest(&w);
            let intent = readers(&w, "scale-in", present(1, 1));
            driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap();
            arm.script(Begin::Refused("Conflict"));
            apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
            cancel_and_seal(&w, &arm, &intent);
            let retire = retire_with(&w, "retire-t", &latest);
            driver(&w, &arm, &retire)
                .reserve_retirement(&w.objects, NOW)
                .unwrap();
            cancel_and_seal(&w, &arm, &retire);
            assert_withdrawn(&w, &published);
            assert_eq!(arm.count(&Verb::Stop), 0);
            recovers_through_the_next_change(&w, &arm, &published, "r1");
        }

        /// An update accepted with a cloud operation ID whose outcome is not
        /// yet known is cancelled, but its cleanup and cancelled seal wait
        /// for that operation to be terminal (it may still act); the
        /// endpoint stays withdrawn throughout and nothing is resent.
        #[test]
        fn an_unknown_scale_in_update_with_an_operation_seals_only_once_terminal() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            arm.script(Begin::Pending("arm-op-update"));
            arm.polls(running(3));
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
            assert_eq!(refused.code, "cloud_outcome_unknown");
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            let d = driver(&w, &arm, &intent);
            arm.polls(running(3));
            assert_eq!(
                d.cleanup(&w.objects, &guards).unwrap_err().code,
                "cloud_outcome_unknown"
            );
            assert_eq!(
                w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
                "cleanup_pending"
            );
            assert_withdrawn(&w, &published);
            // Terminal now (the mock's default poll): resolved, then sealed.
            d.cleanup(&w.objects, &guards).unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert_withdrawn(&w, &published);
            assert_eq!(updates(&arm), 1, "never resent");
            recovers_through_the_next_change(&w, &arm, &published, "r1");
        }

        /// Blocked (documented): an update whose acknowledgement was lost
        /// before any cloud operation ID has no terminal proof, so although
        /// it can be cancelled (its endpoint is withdrawn), its cleanup stays
        /// unknown and the cancelled seal is refused: the slot stays held,
        /// the endpoint withdrawn, and nothing is resent or inferred stopped.
        #[test]
        fn an_unknown_scale_in_update_without_an_operation_never_seals() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            arm.script(Begin::Unknown);
            for _ in 0..3 {
                let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
                assert_eq!(refused.code, "cloud_outcome_unknown");
                assert_withdrawn(&w, &published);
                assert!(slot_unsealed(&w));
            }
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            for _ in 0..2 {
                assert_eq!(
                    driver(&w, &arm, &intent)
                        .cleanup(&w.objects, &guards)
                        .unwrap_err()
                        .code,
                    "cloud_outcome_unknown"
                );
                assert_eq!(
                    w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
                    "cleanup_pending"
                );
            }
            assert_withdrawn(&w, &published);
            assert_eq!(updates(&arm), 1, "never resent");
            let next = readers(&w, "scale-in-again", present(1, 1));
            assert!(
                driver(&w, &arm, &next)
                    .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                    .is_err()
            );
        }

        /// Interrupted after its withdrawal and before any update was
        /// recorded: cancelled with nothing dispatched, sealed with the
        /// route withdrawn, and recovered by the next change.
        #[test]
        fn a_scale_in_interrupted_after_its_withdrawal_is_cancelled_and_recovered() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            withdraw_readers(&w.ops, &w.objects, &intent, &published, ENDPOINT, NOW).unwrap();
            cancel_and_seal(&w, &arm, &intent);
            assert_withdrawn(&w, &published);
            assert_eq!(updates(&arm), 0);
            recovers_through_the_next_change(&w, &arm, &published, "r1");
            assert_eq!(updates(&arm), 1);
        }

        /// EPIC-008 ITEM-020: a same-attempt resume whose route earlier work
        /// already withdrew, with no update recorded, still has only a new
        /// update to make. With no proven update fence it is refused before
        /// any read, record or dispatch; the refusal itself withdraws
        /// nothing and claims nothing about the route, which stays as that
        /// earlier work left it (withdrawn). Once an adapter can update, the
        /// same change runs its one update and republishes with a proof.
        #[test]
        fn a_new_update_after_an_earlier_withdrawal_is_refused_leaving_it_withdrawn() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            withdraw_readers(&w.ops, &w.objects, &intent, &published, ENDPOINT, NOW).unwrap();
            assert_withdrawn(&w, &published);
            let (calls, journal, control) = (
                arm.calls(),
                w.ops.journal(&intent.operation_id).unwrap(),
                w.memory.raw(CONTROL),
            );
            *arm.updates_unproven.lock().unwrap() = true;
            // Any ARM read would fail: the refusal precedes it.
            *arm.read_fails.lock().unwrap() = true;
            for _ in 0..2 {
                let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap_err();
                assert_eq!(refused.code, "update_fence_unproven");
                assert!(
                    refused.message.contains("this refusal withdrew nothing")
                        && !refused.message.contains("published"),
                    "{}",
                    refused.message
                );
                assert_eq!(arm.calls(), calls);
                assert_eq!(w.ops.journal(&intent.operation_id).unwrap(), journal);
                assert_eq!(w.memory.raw(CONTROL), control);
                assert_withdrawn(&w, &published);
                assert!(!held_receipt(&w));
            }
            *arm.read_fails.lock().unwrap() = false;
            *arm.updates_unproven.lock().unwrap() = false;
            receipt_of(&apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap());
            assert_eq!(updates(&arm), 1);
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        /// An update that succeeded but whose reduced fleet was never proven
        /// is cancelled (not rolled back), and the endpoint stays withdrawn
        /// until the next change proves the fleet.
        #[test]
        fn a_succeeded_but_unproven_scale_in_is_cancelled_withdrawn() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_scale(&w, &arm, &intent, None).unwrap_err();
            assert_eq!(refused.code, "fleet_observation_unavailable");
            cancel_and_seal(&w, &arm, &intent);
            assert_withdrawn(&w, &published);
            assert_eq!(arm.count(&Verb::Delete), 0);
            recovers_through_the_next_change(&w, &arm, &published, "r2");
            assert_eq!(updates(&arm), 2);
        }

        /// Legacy state: an update journaled while the endpoint was still
        /// published (before the withdrawal existed) is not cancelled, so no
        /// cancelled seal leaves the endpoint over a fleet it may have
        /// changed. A resume withdraws first; then it can be cancelled, and
        /// the seal still waits for that update to be terminal (here it has
        /// no cloud operation, so it stays blocked).
        #[test]
        fn a_legacy_update_with_the_endpoint_published_is_not_cancelled() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            w.ops
                .record(
                    &intent.operation_id,
                    "worker-a",
                    &Action {
                        resource: READER.into(),
                        operation: "update-app".into(),
                        request_digest: sha(b"legacy update"),
                        destructive: false,
                    },
                )
                .unwrap();
            assert_eq!(
                request_cancel(&w.ops, &w.objects, &intent, NOW)
                    .unwrap_err()
                    .code,
                "readers_in_progress"
            );
            assert_writer_unchanged(&w, Some(ENDPOINT));
            withdraw_readers(&w.ops, &w.objects, &intent, &published, ENDPOINT, NOW).unwrap();
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            assert_eq!(
                driver(&w, &arm, &intent)
                    .cleanup(&w.objects, &guards)
                    .unwrap_err()
                    .code,
                "cloud_outcome_unknown"
            );
            assert_eq!(
                w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
                "cleanup_pending"
            );
            assert_withdrawn(&w, &published);
            assert_eq!(updates(&arm), 0);
        }

        /// Legacy state: an update step journaled and settled by code that
        /// predates the withdrawal, so the endpoint is still published.
        /// Records the exact update action the driver looks up.
        fn legacy_settled_update(w: &World, intent: &Intent, observed: &str) {
            let owner = format!("{}:{T}", crate::server::tenant_provisioning::aca::OWNER_TAG);
            let detail = sha(b"v1");
            let Decision::Dispatch(sequence) = w
                .ops
                .record(
                    &intent.operation_id,
                    "worker-a",
                    &Action {
                        resource: READER.into(),
                        operation: "update-app".into(),
                        request_digest: sha(
                            format!("{owner}\0{READER}\0update-app\0{detail}").as_bytes()
                        ),
                        destructive: false,
                    },
                )
                .unwrap()
            else {
                panic!("a new step");
            };
            w.ops
                .settle(&intent.operation_id, "worker-a", sequence, observed)
                .unwrap();
            assert_writer_unchanged(w, Some(ENDPOINT));
        }

        /// A resumed legacy update that already settled withdraws the
        /// endpoint before the fleet is verified: an unverified fleet never
        /// serves the published reader route, nothing is resent, the proof
        /// republishes it with the receipt, and a replay of the sealed
        /// change is idempotent.
        #[test]
        fn a_resumed_settled_legacy_update_withdraws_before_verifying_the_fleet() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let writer_before = writer_calls(&arm);
            legacy_settled_update(&w, &intent, "updated");
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(2, "r0"))).unwrap_err();
            assert_eq!(refused.code, "reader_fleet_not_reduced");
            assert_withdrawn(&w, &published);
            let refused = apply_scale(&w, &arm, &intent, None).unwrap_err();
            assert_eq!(refused.code, "fleet_observation_unavailable");
            assert_withdrawn(&w, &published);
            let sealed = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap();
            let receipt = receipt_of(&sealed);
            assert_eq!(digest(&w), published);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            // Completed: a replay returns the receipt and moves nothing.
            let replay = apply_scale(&w, &arm, &intent, Some(&fleet_at(2, "r0"))).unwrap();
            assert_eq!(receipt_of(&replay), receipt);
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 0, "the settled update is never resent");
            assert_eq!(writer_calls(&arm), writer_before);
        }

        /// A resumed legacy update that settled failed also withdraws first
        /// (fail-closed), so the change can then be cancelled and recovered;
        /// a resumed legacy update after a cancel won is refused by the
        /// reservation check before anything moves.
        #[test]
        fn a_resumed_failed_legacy_update_withdraws_and_can_then_be_cancelled() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            legacy_settled_update(&w, &intent, "failed:Conflict");
            assert_eq!(
                request_cancel(&w.ops, &w.objects, &intent, NOW)
                    .unwrap_err()
                    .code,
                "readers_in_progress"
            );
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap_err();
            assert_eq!(refused.code, "cloud_action_failed");
            assert_withdrawn(&w, &published);
            cancel_and_seal(&w, &arm, &intent);
            assert_withdrawn(&w, &published);
            let replay = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r0"))).unwrap();
            assert_eq!(replay.outcome(), &TerminalOutcome::Cancelled);
            assert_withdrawn(&w, &published);
            assert_eq!(updates(&arm), 0);
            recovers_through_the_next_change(&w, &arm, &published, "r1");
        }

        /// Cancelled before its withdrawal, a reduction dispatches nothing,
        /// keeps the verified published route, seals `cancelled`, and the
        /// next change anchors through it.
        #[test]
        fn a_scale_in_cancelled_before_withdrawal_dispatches_nothing_and_keeps_the_route() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap_err();
            assert_eq!(refused.code, "operation_not_provisionable");
            assert_eq!(updates(&arm), 0);
            assert_eq!(digest(&w), published);
            let guards = Guards::new(w.memory.clone(), TARGET);
            driver(&w, &arm, &intent)
                .cleanup(&w.objects, &guards)
                .unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert_eq!(digest(&w), published);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            let next = readers(&w, "scale-in-again", present(1, 1));
            add(&w, &arm, &next, "v1", &fleet_at(1, "r1")).unwrap();
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1);
        }

        /// A cancel landing after the pre-dispatch checks but before the
        /// withdrawal wins the control-state CAS: nothing is withdrawn or
        /// dispatched, and the published route stays.
        #[test]
        fn a_cancellation_racing_the_withdrawal_leaves_the_route_and_dispatches_nothing() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let (bw, bintent) = (w.clone(), intent.clone());
            arm.on_read(move || {
                request_cancel(&bw.ops, &bw.objects, &bintent, NOW).unwrap();
            });
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(1, "r1"))).unwrap_err();
            assert_eq!(refused.code, "operation_cancelled");
            assert_eq!(updates(&arm), 0);
            assert_eq!(digest(&w), published);
            let guards = Guards::new(w.memory.clone(), TARGET);
            driver(&w, &arm, &intent)
                .cleanup(&w.objects, &guards)
                .unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        /// A control edit cannot move a reserved route, before or after the
        /// withdrawal (`lifecycle_reserved`), so the withdrawn route can
        /// only be republished by this operation's proof. Stale-route CAS
        /// refusals are unit-tested in control_state.
        #[test]
        fn a_control_edit_cannot_move_a_reserved_or_withdrawn_reader_route() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let drift = |route: Route| {
                w.objects
                    .apply(
                        NOW,
                        &Edit::Directory,
                        Some(&[Route::shared_for_test(OTHER), route]),
                        None,
                    )
                    .err()
                    .unwrap()
                    .code
            };
            let drifted = |w: &World| Route {
                audience: "drifted-audience".into(),
                ..route(w)
            };
            assert_eq!(drift(drifted(&w)), "lifecycle_reserved");
            assert_eq!(digest(&w), published);
            let refused = apply_scale(&w, &arm, &intent, Some(&fleet_at(2, "r1"))).unwrap_err();
            assert_eq!(refused.code, "reader_fleet_not_reduced");
            let withdrawn = route(&w);
            assert_eq!(drift(drifted(&w)), "lifecycle_reserved");
            assert_eq!(
                drift(Route {
                    reader: Some(ENDPOINT.into()),
                    ..withdrawn.clone()
                }),
                "lifecycle_reserved"
            );
            assert_eq!(route(&w), withdrawn);
            assert_writer_unchanged(&w, None);
            assert!(slot_unsealed(&w));
            assert_eq!(updates(&arm), 1);
        }

        /// Only an operation holding the reservation withdraws, and only
        /// from its own reserved route.
        #[test]
        fn a_withdrawal_needs_the_reservation_and_its_reserved_route() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let other = readers(&w, "unreserved", present(1, 1));
            let refused = withdraw_readers(&w.ops, &w.objects, &other, &published, ENDPOINT, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "lifecycle_not_reserved");
            let wrong = sha(b"not the reserved route");
            let refused =
                withdraw_readers(&w.ops, &w.objects, &intent, &wrong, ENDPOINT, NOW).unwrap_err();
            assert_eq!(refused.code, "lifecycle_transition_unavailable");
            assert_eq!(digest(&w), published);
            withdraw_readers(&w.ops, &w.objects, &intent, &published, ENDPOINT, NOW).unwrap();
            assert_writer_unchanged(&w, None);
            // Idempotent once withdrawn.
            withdraw_readers(&w.ops, &w.objects, &intent, &published, ENDPOINT, NOW).unwrap();
            assert_writer_unchanged(&w, None);
        }

        #[test]
        fn removing_readers_unpublishes_the_endpoint_before_stopping_and_cannot_be_cancelled() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            arm.script(Begin::ApplyRunning("arm-op-stop"));
            arm.polls(running(3));
            let refused = d
                .set_readers(&w.objects, None, None, None, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "cloud_outcome_unknown");
            // The endpoint left the route before the stop was dispatched.
            assert_writer_unchanged(&w, None);
            assert!(!held_receipt(&w));
            assert_eq!(
                request_cancel(&w.ops, &w.objects, &intent, NOW)
                    .unwrap_err()
                    .code,
                "readers_in_progress"
            );
            assert_eq!(
                w.ops.release(&w.objects, &intent, NOW).unwrap_err().code,
                "operation_not_terminal"
            );
            let sealed = d.set_readers(&w.objects, None, None, None, NOW).unwrap();
            receipt_of(&sealed);
            assert_writer_unchanged(&w, None);
            assert_eq!(arm.count(&Verb::Stop), 1);
            assert_eq!(writer_calls(&arm), 1, "the writer is never stopped");
            assert!(matches!(
                arm.get(READER).unwrap().revisions,
                Revisions::Complete(r) if r.iter().all(|r| !r.active)
            ));
        }

        /// ITEM-020: a reader removal whose reader needs a new stop, on an
        /// adapter without a proven ownership fence, refuses before the
        /// unpublish: the endpoint stays, nothing is journaled or stopped.
        /// Stopped out of band, the same removal seals with no stop.
        #[test]
        fn reader_removal_without_a_stop_fence_refuses_before_the_unpublish() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            *arm.stops_unproven.lock().unwrap() = true;
            let before = steps(&w, &intent);
            for _ in 0..2 {
                assert_eq!(
                    d.set_readers(&w.objects, None, None, None, NOW)
                        .unwrap_err()
                        .code,
                    "stop_fence_unproven"
                );
            }
            assert_writer_unchanged(&w, Some(ENDPOINT));
            assert_eq!(steps(&w, &intent), before);
            assert_eq!(arm.count(&Verb::Stop), 0);
            let mut reader = arm.get(READER).unwrap();
            if let Revisions::Complete(revisions) = &mut reader.revisions {
                revisions.iter_mut().for_each(|r| r.active = false);
            }
            arm.put(READER, reader);
            let sealed = d.set_readers(&w.objects, None, None, None, NOW).unwrap();
            receipt_of(&sealed);
            assert_writer_unchanged(&w, None);
            assert_eq!(arm.count(&Verb::Stop), 0);
        }

        /// An earlier run unpublished the endpoint and then failed its
        /// readback before recording the stop: a needed new stop is still
        /// refused with no step or dispatch, and the endpoint stays off.
        #[test]
        fn reader_removal_without_a_stop_fence_after_the_unpublish_leaves_it_off() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            *arm.read_fails.lock().unwrap() = true;
            assert_eq!(
                d.set_readers(&w.objects, None, None, None, NOW)
                    .unwrap_err()
                    .code,
                "cloud_outcome_unknown"
            );
            assert_writer_unchanged(&w, None);
            let before = steps(&w, &intent);
            *arm.read_fails.lock().unwrap() = false;
            *arm.stops_unproven.lock().unwrap() = true;
            assert_eq!(
                d.set_readers(&w.objects, None, None, None, NOW)
                    .unwrap_err()
                    .code,
                "stop_fence_unproven"
            );
            assert_writer_unchanged(&w, None);
            assert_eq!(steps(&w, &intent), before);
            assert_eq!(arm.count(&Verb::Stop), 0);
        }

        #[test]
        fn a_cancelled_reader_add_deletes_only_its_reader_and_the_next_one_anchors() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v1"), PinScope::for_test());
            d.set_readers(&w.objects, Some(&profile), Some(&scope), None, NOW)
                .unwrap_err();
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.cleanup(&w.objects, &guards).unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert!(arm.get(READER).is_none());
            assert_eq!(digest(&w), before);
            assert_eq!(writer_calls(&arm), 1);
            let next = readers(&w, "readers-2", present(1, 2));
            add(&w, &arm, &next, "v1", &fleet(1)).unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        fn retire_with(w: &World, key: &str, expected: &str) -> Intent {
            w.ops
                .accept(
                    ADMIN,
                    key,
                    &Payload::Retire {
                        tenant_id: T.into(),
                        expected_receipt: expected.into(),
                        reason: "offboarded".into(),
                        data_disposition: DataDisposition::Retain,
                    },
                    &[],
                    NOW,
                )
                .unwrap()
                .intent
        }

        #[test]
        fn retirement_after_readers_names_the_latest_receipt_and_stops_both_apps() {
            let w = world();
            let arm = MockArm::default();
            let (activation, latest) = with_reader(&w, &arm);
            let stale = retire_with(&w, "retire-stale", &activation);
            assert_eq!(
                driver(&w, &arm, &stale)
                    .reserve_retirement(&w.objects, NOW)
                    .unwrap_err()
                    .code,
                "retirement_receipt_mismatch"
            );
            let intent = retire_with(&w, "retire-t", &latest);
            let d = driver(&w, &arm, &intent);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
            assert_eq!(arm.count(&Verb::Stop), 2);
            for app in [APP1, READER] {
                assert!(matches!(
                    arm.get(app).unwrap().revisions,
                    Revisions::Complete(r) if r.iter().all(|r| !r.active)
                ));
            }
        }

        #[test]
        fn an_overlapping_same_attempt_removal_stops_the_reader_once() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, None, NOW)
                .unwrap();
            let (bw, barm, bintent) = (w.clone(), arm.clone(), intent.clone());
            arm.on_read(move || {
                let sealed = driver(&bw, &barm, &bintent)
                    .set_readers(&bw.objects, None, None, None, NOW)
                    .unwrap();
                receipt_of(&sealed);
            });
            let sealed = driver(&w, &arm, &intent)
                .set_readers(&w.objects, None, None, None, NOW)
                .unwrap();
            receipt_of(&sealed);
            assert_eq!(arm.count(&Verb::Stop), 1);
            assert_writer_unchanged(&w, None);
        }

        // ------------------------------------------- abandoned reader pins

        #[test]
        fn abandoned_pins_are_released_only_for_the_proven_stopped_replica() {
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            let pin = |reason: &str, kind, at| env.sets.pin(&env.set_id, reason, kind, at).unwrap();
            let gone = pin("reader-apply:replica-0", PinKind::Operation, NOW - 10);
            let newer = pin("reader-apply:replica-0", PinKind::Operation, NOW + 10);
            let other = pin("reader-apply:replica-1", PinKind::Operation, NOW - 10);
            let operator = pin("reader-apply:replica-0", PinKind::Operator, NOW - 10);
            let scope = PinScope::for_test();
            let stopped = stopped("replica-0");
            // A stop proof for another tenant or another app frees nothing.
            for foreign in [
                ReplicaStopped::for_test(OTHER, READER, "replica-0", NOW),
                ReplicaStopped::for_test(T, APP1, "replica-0", NOW),
            ] {
                assert_eq!(
                    d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&foreign), NOW)
                        .unwrap_err()
                        .code,
                    "replica_stop_unproven"
                );
            }
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, None, Some(&stopped), NOW)
                    .unwrap_err()
                    .code,
                "pin_scope_unproven"
            );
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), None, NOW)
                    .unwrap_err()
                    .code,
                "replica_stop_unproven"
            );
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                    .unwrap(),
                1
            );
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                    .unwrap(),
                0
            );
            let left: Vec<String> = env
                .sets
                .list()
                .unwrap()
                .sets
                .into_iter()
                .filter_map(|s| s.record)
                .flat_map(|r| r.pins)
                .map(|p| p.id)
                .collect();
            assert!(!left.contains(&gone.id));
            for kept in [newer, other, operator] {
                assert!(left.contains(&kept.id));
            }
        }

        #[test]
        fn abandoned_reader_pin_objects_are_released_for_the_proven_stopped_replica() {
            // design-tenant-provisioning ITEM-008: isolated reader pins are
            // recovered with the same proofs as record pins.
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            let pin = |reason: &str, at| env.sets.pin_reader(&env.set_id, reason, at).unwrap();
            let gone = pin("reader-apply:replica-0", NOW - 10);
            let newer = pin("reader-apply:replica-0", NOW + 10);
            let other = pin("reader-apply:replica-1", NOW - 10);
            let legacy = env
                .sets
                .pin(
                    &env.set_id,
                    "reader-apply:replica-0",
                    PinKind::Operation,
                    NOW - 10,
                )
                .unwrap();
            let scope = PinScope::for_test();
            let stopped = stopped("replica-0");
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, None, Some(&stopped), NOW)
                    .unwrap_err()
                    .code,
                "pin_scope_unproven"
            );
            assert_eq!(env.sets.reader_pins().unwrap().len(), 3);
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                    .unwrap(),
                2
            );
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                    .unwrap(),
                0
            );
            let left: Vec<String> = env
                .sets
                .reader_pins()
                .unwrap()
                .into_iter()
                .map(|(_, pin)| pin.id)
                .collect();
            assert!(!left.contains(&gone.id));
            assert!(left.contains(&newer.id) && left.contains(&other.id));
            assert!(
                env.sets.list().unwrap().sets[0]
                    .record
                    .as_ref()
                    .unwrap()
                    .pins
                    .iter()
                    .all(|p| p.id != legacy.id)
            );
        }

        #[test]
        fn a_pin_left_by_a_denied_reader_release_is_recovered_with_both_proofs() {
            // design-tenant-provisioning ITEM-013, offline composition: the
            // pin is the one a real `ReaderApply` retains when its data read
            // and every pin delete are refused after enrollment and the
            // replica never re-enrolls (fake-store refusals; no Azure RBAC,
            // no production stop proof). Only the control-owned recovery
            // with the pin-scope proof and this replica's stop proof frees
            // it; a recovery whose delete is still refused is journaled
            // uncertain and replayed; another replica's pin is untouched.
            use crate::server::cloud_recovery::tests::{checkpoint_ha, setup_ha};
            let (env, authority, claim) = setup_ha();
            checkpoint_ha(&env, &authority, &claim, 5..=6);
            let other = env
                .sets
                .pin_reader(&env.set_id, "reader-apply:replica-1", 1)
                .unwrap();
            let left = crate::server::reader_apply::tests::leave_denied_reader_pin(
                &env, &authority, &claim,
            );
            let held = || -> Vec<String> {
                let mut ids: Vec<String> = env
                    .sets
                    .reader_pins()
                    .unwrap()
                    .into_iter()
                    .map(|(_, pin)| pin.id)
                    .collect();
                ids.sort();
                ids
            };
            let both = {
                let mut ids = vec![left.clone(), other.id.clone()];
                ids.sort();
                ids
            };
            assert_eq!(held(), both);
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            let scope = PinScope::for_test();
            let stopped = stopped("replica");
            // Missing or foreign proofs refuse and free nothing.
            let refusals = [
                (None, Some(&stopped), "pin_scope_unproven"),
                (Some(&scope), None, "replica_stop_unproven"),
            ];
            for (scope, proof, code) in refusals {
                let error = d
                    .recover_pins(&w.objects, &env.sets, scope, proof, NOW)
                    .unwrap_err();
                assert_eq!(error.code, code);
            }
            for foreign in [
                ReplicaStopped::for_test(OTHER, READER, "replica", NOW),
                ReplicaStopped::for_test(T, APP1, "replica", NOW),
            ] {
                let error = d
                    .recover_pins(&w.objects, &env.sets, Some(&scope), Some(&foreign), NOW)
                    .unwrap_err();
                assert_eq!(error.code, "replica_stop_unproven");
            }
            // A stop proven before the pin was created does not cover it
            // (the reader pinned at simulated time 1 000).
            let early = ReplicaStopped::for_test(T, READER, "replica", 999);
            assert_eq!(
                d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&early), NOW)
                    .unwrap(),
                0
            );
            assert_eq!(held(), both);
            // The delete is still refused during recovery: the release is
            // refused, the pin is kept and the step stays uncertain.
            env.meta
                .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
            let error = d
                .recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                .unwrap_err();
            assert_eq!(error.code, "cloud_store_failed");
            assert_eq!(held(), both);
            let resource = format!("reader-pin/{}/{left}", env.set_id);
            assert!(steps(&w, &intent).contains(&(
                resource.clone(),
                "release-pin".into(),
                StepOutcome::Uncertain {}
            )));
            // Once the delete is allowed the retry replays that step; then
            // nothing is left, and a further retry is a no-op.
            for _ in 0..2 {
                assert_eq!(
                    d.recover_pins(&w.objects, &env.sets, Some(&scope), Some(&stopped), NOW)
                        .unwrap(),
                    0
                );
                assert_eq!(held(), std::slice::from_ref(&other.id));
            }
            assert!(steps(&w, &intent).contains(&(
                resource,
                "release-pin".into(),
                settled("released")
            )));
        }

        #[test]
        fn full_reader_pins_are_freed_by_control_owned_recovery() {
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let held = env.sets.list().unwrap().sets[0]
                .record
                .as_ref()
                .unwrap()
                .pins
                .len();
            for _ in held..MAX_PINS {
                env.sets
                    .pin(
                        &env.set_id,
                        "reader-apply:replica-0",
                        PinKind::Operation,
                        NOW - 1,
                    )
                    .unwrap();
            }
            assert_eq!(
                env.sets
                    .pin(
                        &env.set_id,
                        "reader-apply:replica-1",
                        PinKind::Operation,
                        NOW
                    )
                    .unwrap_err()
                    .code,
                "cloud_pins_full"
            );
            let freed = d
                .recover_pins(
                    &w.objects,
                    &env.sets,
                    Some(&PinScope::for_test()),
                    Some(&stopped("replica-0")),
                    NOW,
                )
                .unwrap();
            assert_eq!(freed, MAX_PINS - held);
            env.sets
                .pin(
                    &env.set_id,
                    "reader-apply:replica-1",
                    PinKind::Operation,
                    NOW,
                )
                .unwrap();
        }

        #[test]
        fn pin_recovery_needs_a_held_reader_reservation() {
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(1, 2));
            let refused = driver(&w, &arm, &intent)
                .recover_pins(
                    &w.objects,
                    &env.sets,
                    Some(&PinScope::for_test()),
                    Some(&stopped("replica-0")),
                    NOW,
                )
                .unwrap_err();
            assert_eq!(refused.code, "operation_not_reserved");
        }

        // ------------------------- 2e53839d review: stale settled plans (H1)

        fn released_by(w: &World) -> Option<String> {
            match w.snapshot().lifecycle(T).map(|e| e.slot.clone()) {
                Some(Slot::Released { operation_id, .. }) => Some(operation_id),
                _ => None,
            }
        }

        /// Plans `intent` against the current anchor, but its reservation
        /// write fails: a settled plan with no slot (a same-attempt
        /// executor that may retry later).
        fn plan_only(w: &World, arm: &MockArm, intent: &Intent, endpoint: Option<&str>) {
            let released = released_by(w);
            w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
            let d = driver(w, arm, intent);
            match intent.kind() {
                Kind::Retire => d.reserve_retirement(&w.objects, NOW).unwrap_err(),
                _ => d.reserve_readers(&w.objects, endpoint, NOW).unwrap_err(),
            };
            assert_eq!(released_by(w), released, "no slot was taken");
        }

        /// A stale plan's retry is refused with no slot and no effect.
        fn assert_stale_refused(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            endpoint: Option<&str>,
            code: &str,
        ) {
            let (calls, released, route) = (arm.calls().len(), released_by(w), digest(w));
            let d = driver(w, arm, intent);
            let refused = match intent.kind() {
                Kind::Retire => d.reserve_retirement(&w.objects, NOW).unwrap_err(),
                _ => d.reserve_readers(&w.objects, endpoint, NOW).unwrap_err(),
            };
            assert_eq!(refused.code, code);
            assert_eq!(released_by(w), released, "the stale plan took no slot");
            assert_eq!(digest(w), route);
            assert_eq!(arm.calls().len(), calls);
            if intent.kind() == Kind::SetReaders {
                d.set_readers(
                    &w.objects,
                    Some(&reader_app("v9")),
                    Some(&PinScope::for_test()),
                    Some(&fleet(1)),
                    NOW,
                )
                .unwrap_err();
                assert_eq!(arm.calls().len(), calls, "no reader app effect");
            }
        }

        #[test]
        fn a_stale_reader_plan_never_reserves_after_another_change_sealed() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let a = readers(&w, "readers-a", present(1, 2));
            plan_only(&w, &arm, &a, Some(ENDPOINT));
            let b = readers(&w, "readers-b", present(1, 2));
            add(&w, &arm, &b, "v1", &fleet(1)).unwrap();
            assert_stale_refused(&w, &arm, &a, Some(ENDPOINT), "readers_unanchored");
            // A fresh change anchored at B's receipt still reserves and seals.
            let c = readers(&w, "readers-c", present(1, 3));
            add(&w, &arm, &c, "v2", &fleet_at(2, "r1")).unwrap();
            assert_eq!(released_by(&w).as_deref(), Some(c.operation_id.as_str()));
        }

        #[test]
        fn a_stale_reader_plan_is_refused_even_when_the_route_is_unchanged() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let a = readers(&w, "readers-a", present(2, 4));
            plan_only(&w, &arm, &a, Some(ENDPOINT));
            let route = digest(&w);
            let b = readers(&w, "readers-b", present(1, 3));
            let rb = receipt_of(&add(&w, &arm, &b, "v2", &fleet_at(2, "r1")).unwrap());
            assert_eq!(digest(&w), route, "a same-endpoint change keeps the route");
            assert_stale_refused(&w, &arm, &a, Some(ENDPOINT), "readers_unanchored");
            let c = readers(&w, "readers-c", present(2, 4));
            add(&w, &arm, &c, "v3", &fleet_at(2, "r2")).unwrap();
            // And a retirement naming B's receipt is stale only after C.
            let stale = retire_with(&w, "retire-b", &rb);
            assert_stale_refused(&w, &arm, &stale, None, "retirement_receipt_mismatch");
        }

        #[test]
        fn a_reader_reservation_racing_a_sealed_change_is_refused_atomically() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            activated(&w, &arm);
            let a = readers(&w, "readers-a", present(1, 2));
            let b = readers(&w, "readers-b", present(1, 2));
            let (bw, barm) = (w.clone(), arm.clone());
            // A's checks pass; B reserves and seals before A's slot write.
            w.memory.hook(Op::Put, CONTROL, move || {
                add(&bw, &barm, &b, "v1", &fleet(1)).unwrap();
            });
            let refused = driver(&w, &arm, &a)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap_err();
            assert_eq!(refused.code, "readers_unanchored");
            assert!(matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Released { .. })
            ));
            assert_stale_refused(&w, &arm, &a, Some(ENDPOINT), "readers_unanchored");
        }

        // ------------------- ITEM-013 prerequisite: pre-claim reader check

        /// The precheck refuses `code` and changes nothing: no ARM call, no
        /// slot, route or journal change, and no claim (another attempt can
        /// still claim the operation when no attempt held it before).
        fn assert_precheck_refused(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            endpoint: Option<&str>,
            code: &str,
        ) {
            let tenant = intent.tenant_id.as_str();
            let before = (
                arm.calls().len(),
                w.snapshot().lifecycle(tenant).cloned(),
                w.snapshot().record_for(tenant).cloned(),
                steps(w, intent),
                w.ops.journal(&intent.operation_id).unwrap().attempt,
            );
            let refused = aca::readers_precheck(&w.ops, &w.objects, intent, endpoint).unwrap_err();
            assert_eq!(refused.code, code);
            let after = (
                arm.calls().len(),
                w.snapshot().lifecycle(tenant).cloned(),
                w.snapshot().record_for(tenant).cloned(),
                steps(w, intent),
                w.ops.journal(&intent.operation_id).unwrap().attempt,
            );
            assert_eq!(after, before, "the precheck is read-only");
        }

        #[test]
        fn an_unanchored_reader_removal_is_refused_before_any_claim() {
            let w = world();
            let arm = MockArm::default();
            let intent = readers_for(&w, OTHER, "other-off", Fleet::Absent {});
            assert_precheck_refused(&w, &arm, &intent, None, "readers_unanchored");
            assert_eq!(w.ops.journal(&intent.operation_id).unwrap().attempt, None);
            // Nothing claimed it: a first attempt still can, and the driver
            // refuses the same way after its claim.
            let refused = driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, None, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "readers_unanchored");
        }

        #[test]
        fn a_stale_planned_reader_removal_is_prechecked_like_its_reservation() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let stale = readers(&w, "readers-off-a", Fleet::Absent {});
            plan_only(&w, &arm, &stale, None);
            let b = readers(&w, "readers-b", present(1, 3));
            add(&w, &arm, &b, "v2", &fleet_at(2, "r1")).unwrap();
            assert_precheck_refused(&w, &arm, &stale, None, "readers_unanchored");
            assert_stale_refused(&w, &arm, &stale, None, "readers_unanchored");
            // A fresh removal anchored at B's receipt passes, claims nothing,
            // and then reserves and seals through the driver.
            let fresh = readers(&w, "readers-off-c", Fleet::Absent {});
            aca::readers_precheck(&w.ops, &w.objects, &fresh, None).unwrap();
            assert!(steps(&w, &fresh).is_empty());
            assert_eq!(w.ops.journal(&fresh.operation_id).unwrap().attempt, None);
            assert_eq!(released_by(&w).as_deref(), Some(b.operation_id.as_str()));
            let d = driver(&w, &arm, &fresh);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            // Reserved against its plan: the precheck still passes.
            aca::readers_precheck(&w.ops, &w.objects, &fresh, None).unwrap();
            receipt_of(&d.set_readers(&w.objects, None, None, None, NOW).unwrap());
            assert_writer_unchanged(&w, None);
            assert_precheck_refused(&w, &arm, &fresh, None, "operation_terminal");
        }

        #[test]
        fn a_planned_removal_whose_route_is_unchanged_still_prechecks() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let off = readers(&w, "readers-off", Fleet::Absent {});
            plan_only(&w, &arm, &off, None);
            // Settled plan, no slot, anchor unchanged: the retry may reserve.
            aca::readers_precheck(&w.ops, &w.objects, &off, None).unwrap();
            driver(&w, &arm, &off)
                .reserve_readers(&w.objects, None, NOW)
                .unwrap();
        }

        #[test]
        fn the_reader_precheck_refuses_invalid_requests_like_the_reservation() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let absent = readers(&w, "absent", Fleet::Absent {});
            assert_precheck_refused(
                &w,
                &arm,
                &absent,
                Some(ENDPOINT),
                "operation_request_invalid",
            );
            let routed = readers(
                &w,
                "routed",
                Fleet::Present {
                    min_replicas: 1,
                    max_replicas: 2,
                    reader_profile: sha(RPROFILE),
                    scaling_rule: sha(RULE),
                    read_routing: ReadRouting::Readers,
                },
            );
            assert_precheck_refused(
                &w,
                &arm,
                &routed,
                Some(ENDPOINT),
                "reader_routing_unqualified",
            );
            let moved = readers(&w, "moved", present(1, 2));
            assert_precheck_refused(
                &w,
                &arm,
                &moved,
                Some("https://elsewhere.internal"),
                "reader_endpoint_changed",
            );
            let create = w.intent_for_t("not-a-reader");
            assert_precheck_refused(&w, &arm, &create, None, "operation_request_invalid");
        }

        // ----- ITEM-013 prerequisite: stop-only IDs from a persisted removal plan

        /// `aca::removal_stop_ids`, asserting it is read-only: no ARM call,
        /// no slot, route or journal change, and no claim.
        fn stop_ids(w: &World, arm: &MockArm, intent: &Intent) -> Result<Vec<String>, ApiError> {
            let tenant = intent.tenant_id.as_str();
            let state = || {
                (
                    arm.calls().len(),
                    w.snapshot().lifecycle(tenant).cloned(),
                    w.snapshot().record_for(tenant).cloned(),
                    steps(w, intent),
                    w.ops.journal(&intent.operation_id).unwrap().attempt,
                )
            };
            let before = state();
            let ids = aca::removal_stop_ids(&w.ops, intent);
            assert_eq!(state(), before, "the derivation is read-only");
            ids
        }

        #[test]
        fn a_removal_plan_yields_exactly_its_reader_apps_as_stop_only_ids() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let off = readers(&w, "readers-off", Fleet::Absent {});
            // Nothing is derived before the plan is persisted.
            let refused = stop_ids(&w, &arm, &off).unwrap_err();
            assert_eq!(refused.code, "readers_unverified");
            plan_only(&w, &arm, &off, None);
            assert_eq!(stop_ids(&w, &arm, &off).unwrap(), vec![READER.to_owned()]);
            let d = driver(&w, &arm, &off);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            assert_eq!(stop_ids(&w, &arm, &off).unwrap(), vec![READER.to_owned()]);
            receipt_of(&d.set_readers(&w.objects, None, None, None, NOW).unwrap());
            // Exactly the apps the removal stopped; never the writer's app.
            let stopped: Vec<String> = arm
                .calls()
                .into_iter()
                .filter(|call| call.verb == Verb::Stop)
                .map(|call| call.resource)
                .collect();
            assert_eq!(stopped, vec![READER.to_owned()]);
            let refused = stop_ids(&w, &arm, &off).unwrap_err();
            assert_eq!(refused.code, "operation_terminal");
        }

        #[test]
        fn stop_only_ids_are_derived_only_from_a_reader_removal() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let grow = readers(&w, "grow", present(1, 3));
            plan_only(&w, &arm, &grow, Some(ENDPOINT));
            let refused = stop_ids(&w, &arm, &grow).unwrap_err();
            assert_eq!(refused.code, "operation_request_invalid");
            let create = w.intent_for_t("not-a-reader");
            let refused = stop_ids(&w, &arm, &create).unwrap_err();
            assert_eq!(refused.code, "operation_request_invalid");
        }

        // ---- ITEM-013 prerequisite: case-insensitive writer/reader exclusion

        /// A strict writer app ID (hex letters in its subscription, a
        /// mixed-case resource group), unlike the fixture `APP1`.
        const WRITER: &str = "/subscriptions/abcdef00-0000-0000-0000-000000000000/resourceGroups/rg-Writer/providers/Microsoft.App/containerApps/w1";

        /// `WRITER` exactly, then valid IDs naming the same ARM resource
        /// (ARM IDs compare ASCII case-insensitively) that differ only in the
        /// case of the resource group, the fixed path segments or the
        /// subscription. App names are lowercase-only, so the name stays.
        fn writer_aliases() -> Vec<String> {
            let ids = vec![
                WRITER.to_owned(),
                WRITER.replace("rg-Writer", "RG-WRITER"),
                WRITER
                    .replace("/resourceGroups/", "/RESOURCEGROUPS/")
                    .replace(
                        "/providers/Microsoft.App/containerApps/",
                        "/PROVIDERS/microsoft.app/CONTAINERAPPS/",
                    ),
                WRITER.replace("/subscriptions/abcdef00", "/SUBSCRIPTIONS/ABCDEF00"),
            ];
            for id in &ids {
                assert!(
                    crate::server::tenant_provisioning::resource_id::parse(id).is_some(),
                    "{id}"
                );
                assert!(id.eq_ignore_ascii_case(WRITER));
            }
            ids
        }

        /// `T`'s writer created as `WRITER`, activated and sealed.
        fn activated_writer(w: &World, arm: &MockArm) {
            let intent = reserved(w);
            driver(w, arm, &intent)
                .provision(
                    &w.objects,
                    &ready(vec![desired(WRITER, true, Ownership::Owned)]),
                )
                .unwrap();
            activate(
                &w.ops,
                &w.objects,
                &intent,
                &writer_route(T),
                &sha(b"p"),
                NOW,
            )
            .unwrap();
            w.ops.release(&w.objects, &intent, NOW).unwrap();
        }

        /// Settles `observed` as a step of `intent` under the driver's
        /// attempt: journal state an earlier build could have left.
        fn journal_settled(
            w: &World,
            intent: &Intent,
            resource: &str,
            operation: &str,
            observed: &str,
        ) {
            w.ops.claim(&intent.operation_id, "worker-a", None).unwrap();
            let action = Action {
                resource: resource.into(),
                operation: operation.into(),
                request_digest: if resource == "control/receipt" {
                    intent.request_digest.clone()
                } else {
                    sha(format!("{resource}\0{operation}").as_bytes())
                },
                destructive: false,
            };
            let Decision::Dispatch(sequence) = w
                .ops
                .record(&intent.operation_id, "worker-a", &action)
                .unwrap()
            else {
                panic!("a new step");
            };
            w.ops
                .settle(&intent.operation_id, "worker-a", sequence, observed)
                .unwrap();
        }

        #[test]
        fn a_reader_profile_naming_the_writer_in_any_case_is_refused_before_any_arm_call() {
            for alias in writer_aliases() {
                let w = world();
                let arm = MockArm::default();
                activated_writer(&w, &arm);
                let intent = readers(&w, "alias", present(1, 2));
                let d = driver(&w, &arm, &intent);
                d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
                let before = (arm.calls().len(), steps(&w, &intent), route(&w));
                let profile = ready(vec![Desired {
                    resource: alias.clone(),
                    config_digest: sha(b"v1"),
                    app: true,
                    ownership: Ownership::Owned,
                }]);
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&PinScope::for_test()),
                        Some(&fleet(1)),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                assert_eq!(
                    (arm.calls().len(), steps(&w, &intent), route(&w)),
                    before,
                    "{alias}: no ARM call, step or route change"
                );
                assert!(!held_receipt(&w));
            }
        }

        #[test]
        fn internal_reader_origin_requires_readback_before_observation_and_on_replay() {
            let w = world();
            let arm = MockArm::default();
            activated_writer(&w, &arm);
            let intent = readers(&w, "internal-reader", present(1, 2));
            let d = driver(&w, &arm, &intent);
            let origin = "https://r1.internal.blue-1.westus2.azurecontainerapps.io";
            d.reserve_readers(&w.objects, Some(origin), NOW).unwrap();
            assert!(aca::reader_apps(&w.ops, &w.objects, &intent, Some(ENDPOINT)).is_err());
            for _ in 0..2 {
                let result = d.set_readers_observing(
                    &w.objects,
                    Some(&reader_app("v1")),
                    Some(&PinScope::for_test()),
                    &|_| panic!("observed unverified reader origin"),
                    NOW,
                );
                assert_eq!(result.err().unwrap().code, "served_endpoint_unproven");
                assert_writer_unchanged(&w, None);
                assert!(!held_receipt(&w));
            }
            *arm.reader_origin.lock().unwrap() = Some(origin.into());
            let result = d.set_readers_observing(
                &w.objects,
                Some(&reader_app("v1")),
                Some(&PinScope::for_test()),
                &|_| {
                    *arm.reader_origin.lock().unwrap() = Some(origin.replace("blue-1", "blue-2"));
                    Ok(fleet(1))
                },
                NOW,
            );
            assert_eq!(result.err().unwrap().code, "served_endpoint_unproven");
            assert_writer_unchanged(&w, None);
            assert!(!held_receipt(&w));
            *arm.reader_origin.lock().unwrap() = Some(origin.into());
            d.set_readers_observing(
                &w.objects,
                Some(&reader_app("v1")),
                Some(&PinScope::for_test()),
                &|_| Ok(fleet(1)),
                NOW,
            )
            .unwrap();
            assert_writer_unchanged(&w, Some(origin));
            assert_eq!(
                arm.calls()
                    .iter()
                    .filter(|call| call.resource == READER)
                    .count(),
                1
            );
        }

        #[test]
        fn internal_reader_origin_rechecks_settled_environment_before_dispatch() {
            let w = world();
            let arm = MockArm::default();
            activated_writer(&w, &arm);
            let intent = readers(&w, "internal-environment", present(1, 2));
            let d = driver(&w, &arm, &intent);
            let origin = "https://r1.internal.blue-1.westus2.azurecontainerapps.io";
            let env = READER_STORAGE.split_once("/storages/").unwrap().0;
            let environment = desired(env, false, Ownership::Verified);
            let profile = ready(vec![
                environment.clone(),
                desired(READER, true, Ownership::Owned),
            ]);
            d.reserve_readers(&w.objects, Some(origin), NOW).unwrap();
            let attempt = || {
                d.set_readers_observing(
                    &w.objects,
                    Some(&profile),
                    Some(&PinScope::for_test()),
                    &|_| panic!("unverified origin"),
                    NOW,
                )
            };
            arm.put(env, plain(None, &environment.config_digest));
            assert_eq!(attempt().err().unwrap().code, "served_endpoint_unproven");
            arm.put(env, plain(None, &sha(b"another domain")));
            assert_eq!(attempt().err().unwrap().code, "prerequisite_mismatch");
            assert_writer_unchanged(&w, None);
            assert_eq!(
                arm.calls()
                    .iter()
                    .filter(|call| call.resource == READER)
                    .count(),
                1
            );
        }

        #[test]
        fn a_distinct_reader_beside_a_strict_writer_is_created_and_removed() {
            let w = world();
            let arm = MockArm::default();
            activated_writer(&w, &arm);
            let naming_writer = |arm: &MockArm| {
                arm.calls()
                    .into_iter()
                    .filter(|call| call.resource.eq_ignore_ascii_case(WRITER))
                    .count()
            };
            let writer_before = naming_writer(&arm);
            let intent = readers(&w, "readers-1", present(1, 2));
            receipt_of(&add(&w, &arm, &intent, "v1", &fleet(1)).unwrap());
            assert_writer_unchanged(&w, Some(ENDPOINT));
            let off = readers(&w, "readers-off", Fleet::Absent {});
            plan_only(&w, &arm, &off, None);
            assert_eq!(stop_ids(&w, &arm, &off).unwrap(), vec![READER.to_owned()]);
            let d = driver(&w, &arm, &off);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            receipt_of(&d.set_readers(&w.objects, None, None, None, NOW).unwrap());
            // The reader change never addressed the writer app in any case.
            assert_eq!(naming_writer(&arm), writer_before);
            assert_eq!(
                arm.calls()
                    .into_iter()
                    .filter(|call| call.verb == Verb::Stop)
                    .map(|call| call.resource)
                    .collect::<Vec<_>>(),
                vec![READER.to_owned()]
            );
        }

        /// A removal plan persisted with a `reader=` app aliasing its own
        /// writer app: no stop-only ID is derived, it is not reserved, and
        /// applying it is refused before the endpoint is withdrawn or
        /// anything is stopped.
        #[test]
        fn a_persisted_removal_plan_aliasing_its_writer_withdraws_and_stops_nothing() {
            for alias in writer_aliases() {
                let w = world();
                let arm = MockArm::default();
                activated_writer(&w, &arm);
                let first = readers(&w, "readers-1", present(1, 2));
                add(&w, &arm, &first, "v1", &fleet(1)).unwrap();
                let off = readers(&w, "readers-off", Fleet::Absent {});
                let mut target = route(&w);
                target.reader = None;
                let plan = [
                    first.operation_id.clone(),
                    digest(&w),
                    format!(
                        "target={}",
                        crate::server::control_state::route_digest(&target)
                    ),
                    "endpoint=-".into(),
                    WRITER.into(),
                    format!("reader={READER}"),
                    format!("reader={alias}"),
                ]
                .join(" ");
                journal_settled(&w, &off, "control/receipt", "verify", &plan);
                let refused = stop_ids(&w, &arm, &off).unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                let d = driver(&w, &arm, &off);
                let refused = d.reserve_readers(&w.objects, None, NOW).unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                // Unreserved, applying it is still refused before any call.
                let before = (arm.calls().len(), steps(&w, &off));
                let refused = d
                    .set_readers(&w.objects, None, None, None, NOW)
                    .unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                assert_eq!((arm.calls().len(), steps(&w, &off)), before, "{alias}");
                // The endpoint was not withdrawn and nothing was sealed.
                assert_writer_unchanged(&w, Some(ENDPOINT));
                assert!(!held_receipt(&w));
                assert!(w.ops.terminal(&off.operation_id).unwrap().is_none());
            }
        }

        /// A removal of `T`'s reader (beside the `WRITER` app) whose plan is
        /// persisted as an earlier build could have left it, with `extra`
        /// `reader=` apps after the real reader app.
        fn persisted_removal(w: &World, arm: &MockArm, extra: &[&str]) -> Intent {
            activated_writer(w, arm);
            let first = readers(w, "readers-1", present(1, 2));
            add(w, arm, &first, "v1", &fleet(1)).unwrap();
            let off = readers(w, "readers-off", Fleet::Absent {});
            let mut target = route(w);
            target.reader = None;
            let plan = [
                first.operation_id.clone(),
                digest(w),
                format!(
                    "target={}",
                    crate::server::control_state::route_digest(&target)
                ),
                "endpoint=-".into(),
                WRITER.into(),
                format!("reader={READER}"),
            ]
            .into_iter()
            .chain(extra.iter().map(|id| format!("reader={id}")))
            .collect::<Vec<_>>()
            .join(" ");
            journal_settled(w, &off, "control/receipt", "verify", &plan);
            off
        }

        /// A persisted removal plan aliasing its own writer app (exactly or
        /// in ASCII case) is refused by the pre-claim check and by the
        /// reservation, before any slot, route, journal or ARM change; a
        /// plan of distinct apps still prechecks and reserves.
        #[test]
        fn a_persisted_removal_plan_aliasing_its_writer_is_refused_before_reservation() {
            for alias in writer_aliases() {
                let w = world();
                let arm = MockArm::default();
                let off = persisted_removal(&w, &arm, &[&alias]);
                assert_precheck_refused(&w, &arm, &off, None, "reader_app_mismatch");
                let d = driver(&w, &arm, &off);
                let state = || {
                    (
                        arm.calls().len(),
                        w.snapshot().lifecycle(T).cloned(),
                        route(&w),
                        steps(&w, &off),
                        w.ops.journal(&off.operation_id).unwrap().attempt,
                    )
                };
                let before = state();
                let refused = d.reserve_readers(&w.objects, None, NOW).unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                assert_eq!(state(), before, "{alias}: nothing reserved or recorded");
                assert!(matches!(
                    w.snapshot().lifecycle(T).map(|e| &e.slot),
                    Some(Slot::Released { .. })
                ));
                assert_writer_unchanged(&w, Some(ENDPOINT));
            }
            let w = world();
            let arm = MockArm::default();
            let off = persisted_removal(&w, &arm, &[]);
            aca::readers_precheck(&w.ops, &w.objects, &off, None).unwrap();
            let d = driver(&w, &arm, &off);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            aca::readers_precheck(&w.ops, &w.objects, &off, None).unwrap();
            receipt_of(&d.set_readers(&w.objects, None, None, None, NOW).unwrap());
        }

        /// An anchor whose journal records a created reader app aliasing its
        /// writer app (state an earlier build could have left) anchors no
        /// further reader change: the precheck and the reservation refuse
        /// it before any plan, claim or ARM call.
        #[test]
        fn an_anchor_whose_reader_aliases_its_writer_plans_no_reader_change() {
            for alias in writer_aliases() {
                let w = world();
                let arm = MockArm::default();
                activated_writer(&w, &arm);
                let first = readers(&w, "readers-1", present(1, 2));
                let d = driver(&w, &arm, &first);
                d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
                journal_settled(&w, &first, &alias, "create-app", "created");
                d.set_readers(
                    &w.objects,
                    Some(&reader_app("v1")),
                    Some(&PinScope::for_test()),
                    Some(&fleet(1)),
                    NOW,
                )
                .unwrap();
                let off = readers(&w, "readers-off", Fleet::Absent {});
                assert_precheck_refused(&w, &arm, &off, None, "reader_app_mismatch");
                let calls = arm.calls().len();
                let refused = driver(&w, &arm, &off)
                    .reserve_readers(&w.objects, None, NOW)
                    .unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{alias}");
                assert!(steps(&w, &off).is_empty());
                assert_eq!(arm.calls().len(), calls);
                assert_writer_unchanged(&w, Some(ENDPOINT));
            }
        }

        // ---- ITEM-013 prerequisite: an existing reader named in another case

        /// `READER` exactly, then valid IDs naming the same ARM resource
        /// (ARM IDs compare ASCII case-insensitively) that differ only in the
        /// case of the resource group, the fixed path segments or the
        /// subscription segment. `READER`'s subscription GUID has no letters
        /// and app names are lowercase-only, so those stay.
        fn reader_aliases() -> Vec<String> {
            let ids = vec![
                READER.to_owned(),
                READER.replace("/resourceGroups/g/", "/resourceGroups/G/"),
                READER
                    .replace("/resourceGroups/", "/RESOURCEGROUPS/")
                    .replace(
                        "/providers/Microsoft.App/containerApps/",
                        "/PROVIDERS/microsoft.app/CONTAINERAPPS/",
                    ),
                READER.replace("/subscriptions/", "/SUBSCRIPTIONS/"),
            ];
            for id in &ids {
                assert!(
                    crate::server::tenant_provisioning::resource_id::parse(id).is_some(),
                    "{id}"
                );
                assert!(id.eq_ignore_ascii_case(READER));
            }
            ids
        }

        fn reader_named(resource: &str, config: &str) -> Preflighted {
            ready(vec![Desired {
                resource: resource.into(),
                config_digest: sha(config.as_bytes()),
                app: true,
                ownership: Ownership::Owned,
            }])
        }

        /// A profile naming the tenant's existing reader app in another
        /// ASCII case is the same ARM resource: it is updated in place
        /// exactly once (never created again, the writer never touched),
        /// the endpoint is withdrawn before the update is dispatched, stays
        /// withdrawn while the fleet is unverified, and returns with the
        /// receipt only once the fleet (whose replicas report the app ID as
        /// created) is proven. Routing stays `WriterOnly`. Mock ARM only.
        #[test]
        fn an_existing_reader_named_in_another_case_is_updated_in_place_once() {
            for alias in reader_aliases() {
                let w = Arc::new(world());
                let arm = Arc::new(MockArm::default());
                let (_, first) = with_reader(&w, &arm);
                let published = digest(&w);
                let writer_before = writer_calls(&arm);
                let puts = |arm: &MockArm| {
                    arm.calls()
                        .iter()
                        .filter(|c| matches!(c.verb, Verb::Put { .. }))
                        .count()
                };
                let puts_before = puts(&arm);
                let intent = readers(&w, "readers-2", present(2, 4));
                let d = driver(&w, &arm, &intent);
                d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
                let at_dispatch = Arc::new(Mutex::new(None));
                let (bw, seen) = (w.clone(), at_dispatch.clone());
                arm.on_begin(move || {
                    *seen.lock().unwrap() =
                        Some(bw.snapshot().record_for(T).unwrap().reader.clone());
                });
                let (profile, scope) = (reader_named(&alias, "v2"), PinScope::for_test());
                let set = |observed: &FleetObservation| {
                    d.set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        Some(observed),
                        NOW,
                    )
                };
                // Updated, but the replicas still run the old revision.
                let refused = set(&fleet_at(3, "r0")).unwrap_err();
                assert_eq!(refused.code, "replica_ineligible", "{alias}");
                assert_eq!(
                    *at_dispatch.lock().unwrap(),
                    Some(None),
                    "{alias}: the endpoint left the route before the update was dispatched"
                );
                assert_writer_unchanged(&w, None);
                assert!(!held_receipt(&w), "{alias}");
                // Proven on the updated revision: the endpoint returns.
                let sealed = set(&fleet_at(3, "r1")).unwrap();
                assert_ne!(receipt_of(&sealed), first, "{alias}");
                assert_eq!(digest(&w), published, "{alias}");
                assert_writer_unchanged(&w, Some(ENDPOINT));
                let updates: Vec<Call> = arm
                    .calls()
                    .into_iter()
                    .filter(|c| matches!(c.verb, Verb::Update { .. }))
                    .collect();
                assert_eq!(updates.len(), 1, "{alias}: updated exactly once");
                assert!(updates[0].resource.eq_ignore_ascii_case(READER));
                assert_eq!(puts(&arm), puts_before, "{alias}: nothing created");
                assert_eq!(
                    arm.resources
                        .lock()
                        .unwrap()
                        .keys()
                        .filter(|id| id.eq_ignore_ascii_case(READER))
                        .count(),
                    1,
                    "{alias}: one reader app"
                );
                assert_eq!(arm.get(READER).unwrap().config_digest, sha(b"v2"));
                assert_eq!(writer_calls(&arm), writer_before, "{alias}");
                // The next change still anchors on exactly one reader app.
                let off = readers(&w, "readers-off", Fleet::Absent {});
                plan_only(&w, &arm, &off, None);
                assert_eq!(stop_ids(&w, &arm, &off).unwrap(), vec![READER.to_owned()]);
            }
        }

        /// A profile naming a different reader app (not a case variant of
        /// the tenant's) is still refused before any ARM call, step or
        /// route change.
        #[test]
        fn a_distinct_reader_app_is_still_refused_without_effects() {
            for other in [
                READER.replace("/containerApps/r1", "/containerApps/r2"),
                READER.replace("/resourceGroups/g/", "/resourceGroups/g2/"),
            ] {
                let w = world();
                let arm = MockArm::default();
                with_reader(&w, &arm);
                let intent = readers(&w, "readers-2", present(2, 4));
                let d = driver(&w, &arm, &intent);
                d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
                let before = (arm.calls().len(), steps(&w, &intent), route(&w));
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&reader_named(&other, "v2")),
                        Some(&PinScope::for_test()),
                        Some(&fleet_at(3, "r1")),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, "reader_app_mismatch", "{other}");
                assert_eq!(
                    (arm.calls().len(), steps(&w, &intent), route(&w)),
                    before,
                    "{other}: no ARM call, step or route change"
                );
                assert_writer_unchanged(&w, Some(ENDPOINT));
                assert!(!held_receipt(&w));
            }
        }

        // ---- ITEM-013: a retry recasing the reader ID keeps one update

        /// The reserved scale-in applied with a profile naming the reader
        /// app as `id` (config `v1`, as `apply_scale`).
        fn apply_named(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            id: &str,
            observed: Option<&FleetObservation>,
        ) -> Result<Sealed, ApiError> {
            apply_config(w, arm, intent, id, "v1", observed)
        }

        fn apply_config(
            w: &World,
            arm: &MockArm,
            intent: &Intent,
            id: &str,
            config: &str,
            observed: Option<&FleetObservation>,
        ) -> Result<Sealed, ApiError> {
            driver(w, arm, intent).set_readers(
                &w.objects,
                Some(&reader_named(id, config)),
                Some(&PinScope::for_test()),
                observed,
                NOW,
            )
        }

        /// Journals `intent`'s fleet eligibility for `READER` as settled:
        /// the fleet was proven, then the publication was interrupted.
        fn settle_eligible(w: &World, intent: &Intent) {
            settle_eligible_as(w, intent, READER);
        }

        /// As `settle_eligible`, keyed by reader casing `app`.
        fn settle_eligible_as(w: &World, intent: &Intent, app: &str) {
            let sequence = eligible_step(w, intent, app);
            w.ops
                .settle(&intent.operation_id, "worker-a", sequence, "eligible")
                .unwrap();
        }

        /// A settled fleet proof in one casing never lets a retry in that
        /// casing publish past an uncertain proof in another: the route
        /// stays withdrawn with no receipt or seal while the proof is
        /// uncertain (a stale fleet leaves it so). Only a fresh proof on a
        /// current fleet reconciles that same step, then publishes and
        /// seals; the update is never resent.
        #[test]
        fn a_settled_proof_in_one_casing_never_publishes_past_an_uncertain_one() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_named(&w, &arm, &intent, &ids[0], Some(&fleet_at(2, "r1")));
            assert_eq!(refused.unwrap_err().code, "reader_fleet_not_reduced");
            settle_eligible_as(&w, &intent, &ids[0]);
            let pending = eligible_step(&w, &intent, &ids[1]);
            let uncertain = |w: &World| {
                w.ops
                    .journal(&intent.operation_id)
                    .unwrap()
                    .steps
                    .iter()
                    .any(|s| s.sequence == pending && s.outcome == StepOutcome::Uncertain {})
            };
            for fleet in [None, Some(fleet_at(1, "r0")), Some(fleet_at(2, "r1"))] {
                let refused = apply_named(&w, &arm, &intent, &ids[0], fleet.as_ref());
                assert!(refused.is_err());
                assert_withdrawn(&w, &published);
                assert!(!held_receipt(&w));
                assert!(slot_unsealed(&w));
                assert!(uncertain(&w), "the proof stays uncertain");
                assert_eq!(updates(&arm), 1, "never resent");
            }
            let sealed = apply_named(&w, &arm, &intent, &ids[0], Some(&fleet_at(1, "r1")));
            receipt_of(&sealed.unwrap());
            assert!(!uncertain(&w), "reconciled by the fresh proof");
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1);
            assert_eq!(
                update_steps(&w, &intent),
                vec![(READER.to_owned(), settled("updated"))]
            );
        }

        /// Journals `intent`'s fleet eligibility for reader `app` as a new,
        /// uncertain step (a proof interrupted before it was settled).
        fn eligible_step(w: &World, intent: &Intent, app: &str) -> u64 {
            let journal = w.ops.journal(&intent.operation_id).unwrap();
            let target = journal
                .steps
                .iter()
                .find_map(|s| match &s.outcome {
                    StepOutcome::Settled { observed } if s.action.resource == "control/receipt" => {
                        observed
                            .split(' ')
                            .find_map(|word| word.strip_prefix("target="))
                            .map(str::to_owned)
                    }
                    _ => None,
                })
                .unwrap();
            let owner = format!("{}:{T}", crate::server::tenant_provisioning::aca::OWNER_TAG);
            let resource = format!("fleet/{app}");
            let Decision::Dispatch(sequence) = w
                .ops
                .record(
                    &intent.operation_id,
                    "worker-a",
                    &Action {
                        resource: resource.clone(),
                        operation: "eligible".into(),
                        request_digest: sha(
                            format!("{owner}\0{resource}\0eligible\0{target}").as_bytes()
                        ),
                        destructive: false,
                    },
                )
                .unwrap()
            else {
                panic!("a new step");
            };
            sequence
        }

        /// An uncertain fleet proof (no cloud effect) does not block
        /// replaying its own settled update, but never lets another action
        /// past it: a retry at another configuration is refused
        /// `prior_action_unknown` by the journal with nothing dispatched; a
        /// retry of the settled update in another casing is not resent and,
        /// on a stale fleet, is refused without publishing; the proof's own
        /// casing reconciles it on a current fleet and seals.
        #[test]
        fn an_uncertain_fleet_proof_lets_no_other_action_past_it() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_named(&w, &arm, &intent, &ids[0], Some(&fleet_at(2, "r1")));
            assert_eq!(refused.unwrap_err().code, "reader_fleet_not_reduced");
            eligible_step(&w, &intent, &ids[0]);
            let refused = apply_config(&w, &arm, &intent, &ids[1], "v2", Some(&fleet_at(1, "r1")));
            assert_eq!(refused.unwrap_err().code, "prior_action_unknown");
            assert_withdrawn(&w, &published);
            assert!(!held_receipt(&w));
            assert!(slot_unsealed(&w));
            assert_eq!(updates(&arm), 1, "nothing dispatched");
            let refused = apply_named(&w, &arm, &intent, &ids[1], Some(&fleet_at(1, "r0")));
            assert_eq!(refused.unwrap_err().code, "replica_ineligible");
            assert_withdrawn(&w, &published);
            assert!(!held_receipt(&w));
            assert!(slot_unsealed(&w));
            assert_eq!(updates(&arm), 1, "never resent");
            assert_eq!(
                update_steps(&w, &intent),
                vec![(READER.to_owned(), settled("updated"))]
            );
            let sealed = apply_named(&w, &arm, &intent, &ids[0], Some(&fleet_at(1, "r1")));
            receipt_of(&sealed.unwrap());
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1);
        }

        /// v1 updated (settled) and its fleet proven (the publication
        /// interrupted), then a v2 update whose cloud operation is still
        /// running: a retry back to v1, in any casing, never replays the
        /// settled v1 step (or the settled proof) past the uncertain v2
        /// one. It is refused `prior_action_unknown` with nothing resent or
        /// published while v2 may still act. Once v2 is terminal (failed),
        /// the v1 retry proves the fleet and seals.
        #[test]
        fn an_uncertain_newer_update_blocks_replaying_an_older_settled_config() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_config(&w, &arm, &intent, READER, "v1", Some(&fleet_at(2, "r1")));
            assert_eq!(refused.unwrap_err().code, "reader_fleet_not_reduced");
            settle_eligible(&w, &intent);
            arm.script(Begin::Pending("arm-op-v2"));
            arm.polls(running(3));
            let refused = apply_config(&w, &arm, &intent, READER, "v2", Some(&fleet_at(1, "r1")));
            assert_eq!(refused.unwrap_err().code, "cloud_outcome_unknown");
            for id in [&ids[0], &ids[1]] {
                let refused = apply_config(&w, &arm, &intent, id, "v1", Some(&fleet_at(1, "r1")));
                assert_eq!(refused.unwrap_err().code, "prior_action_unknown", "{id}");
                assert_withdrawn(&w, &published);
                assert!(!held_receipt(&w), "{id}");
                assert!(slot_unsealed(&w), "{id}");
                assert_eq!(updates(&arm), 2, "{id}: never resent");
            }
            assert_eq!(
                update_steps(&w, &intent),
                vec![
                    (READER.to_owned(), settled("updated")),
                    (READER.to_owned(), StepOutcome::Uncertain {}),
                ]
            );
            // v2 terminal (failed): nothing may act; v1 is proven and sealed.
            arm.polls([Ok(Poll::Failed("ProvisioningFailed".into()))]);
            let refused = apply_config(&w, &arm, &intent, &ids[2], "v2", Some(&fleet_at(1, "r1")));
            assert_eq!(refused.unwrap_err().code, "cloud_action_failed");
            assert_withdrawn(&w, &published);
            let sealed = apply_config(&w, &arm, &intent, &ids[1], "v1", Some(&fleet_at(1, "r1")));
            receipt_of(&sealed.unwrap());
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 2);
        }

        /// A settled update and fleet proof are not replayed past an
        /// unrelated uncertain step (the journal-wide guard): refused
        /// `prior_action_unknown`, the endpoint withdrawn, nothing resent or
        /// published.
        #[test]
        fn an_unrelated_uncertain_step_blocks_replaying_a_settled_update() {
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_named(&w, &arm, &intent, READER, Some(&fleet_at(2, "r1")));
            assert_eq!(refused.unwrap_err().code, "reader_fleet_not_reduced");
            settle_eligible(&w, &intent);
            w.ops
                .record(
                    &intent.operation_id,
                    "worker-a",
                    &Action {
                        resource: "pin/set/pin".into(),
                        operation: "release-pin".into(),
                        request_digest: sha(b"unrelated"),
                        destructive: true,
                    },
                )
                .unwrap();
            for id in reader_aliases() {
                let refused = apply_named(&w, &arm, &intent, &id, Some(&fleet_at(1, "r1")));
                assert_eq!(refused.unwrap_err().code, "prior_action_unknown", "{id}");
                assert_withdrawn(&w, &published);
                assert!(!held_receipt(&w), "{id}");
                assert!(slot_unsealed(&w), "{id}");
            }
            assert_eq!(updates(&arm), 1);
        }

        /// The journal's `update-app` steps: (resource, outcome).
        fn update_steps(w: &World, intent: &Intent) -> Vec<(String, StepOutcome)> {
            steps(w, intent)
                .into_iter()
                .filter(|(_, op, _)| op == "update-app")
                .map(|(resource, _, outcome)| (resource, outcome))
                .collect()
        }

        /// An update accepted with a cloud operation whose outcome is still
        /// unknown is reconciled (polled, never resent) by retries whose
        /// profiles recase the reader ID, including the exact original ID:
        /// one journal action, keyed by the plan's reader name, resolves
        /// once the operation is terminal, and the endpoint stays withdrawn
        /// until the reduced fleet is proven.
        #[test]
        fn a_recased_retry_reconciles_the_same_uncertain_update() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            arm.script(Begin::ApplyRunning("arm-op-update"));
            arm.polls(running(3));
            let refused = apply_named(&w, &arm, &intent, &ids[1], Some(&fleet_at(1, "r1")));
            assert_eq!(refused.unwrap_err().code, "cloud_outcome_unknown");
            for id in [&ids[0], &ids[2]] {
                arm.polls(running(3));
                let refused = apply_named(&w, &arm, &intent, id, Some(&fleet_at(1, "r1")));
                assert_eq!(refused.unwrap_err().code, "cloud_outcome_unknown", "{id}");
                assert_withdrawn(&w, &published);
                assert!(slot_unsealed(&w), "{id}");
            }
            // Terminal now (the mock's default poll): settled, proven, sealed.
            let sealed = apply_named(&w, &arm, &intent, &ids[3], Some(&fleet_at(1, "r1")));
            receipt_of(&sealed.unwrap());
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1, "never resent");
            assert_eq!(
                update_steps(&w, &intent),
                vec![(READER.to_owned(), settled("updated"))]
            );
        }

        /// A settled update whose fleet is not yet proven is never resent by
        /// a retry recasing the reader ID: the endpoint stays withdrawn while
        /// the fleet is unverified or unobserved and returns with the
        /// receipt once the reduced fleet is proven.
        #[test]
        fn a_recased_retry_never_resends_a_settled_unverified_update() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            let refused = apply_named(&w, &arm, &intent, &ids[1], Some(&fleet_at(2, "r1")));
            assert_eq!(refused.unwrap_err().code, "reader_fleet_not_reduced");
            for (id, observed, code) in [
                (&ids[2], None, "fleet_observation_unavailable"),
                (&ids[0], Some(fleet_at(2, "r1")), "reader_fleet_not_reduced"),
                (&ids[3], Some(fleet_at(1, "r0")), "replica_ineligible"),
            ] {
                let refused = apply_named(&w, &arm, &intent, id, observed.as_ref());
                assert_eq!(refused.unwrap_err().code, code, "{id}");
                assert_withdrawn(&w, &published);
                assert!(!held_receipt(&w), "{id}");
                assert_eq!(updates(&arm), 1, "{id}: never resent");
            }
            let sealed = apply_named(&w, &arm, &intent, &ids[2], Some(&fleet_at(1, "r1")));
            receipt_of(&sealed.unwrap());
            assert_eq!(digest(&w), published);
            assert_eq!(updates(&arm), 1);
            assert_eq!(
                update_steps(&w, &intent),
                vec![(READER.to_owned(), settled("updated"))]
            );
        }

        /// An update whose acknowledgement was lost before any cloud
        /// operation ID stays unknown under recased retries: never resent,
        /// never `prior_action_unknown`, the endpoint withdrawn.
        #[test]
        fn a_recased_retry_of_an_update_without_an_operation_stays_unknown() {
            let ids = reader_aliases();
            let w = world();
            let arm = MockArm::default();
            let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
            arm.script(Begin::Unknown);
            for id in [&ids[1], &ids[0], &ids[2], &ids[1]] {
                let refused = apply_named(&w, &arm, &intent, id, Some(&fleet_at(1, "r0")));
                assert_eq!(refused.unwrap_err().code, "cloud_outcome_unknown", "{id}");
                assert_withdrawn(&w, &published);
                assert!(slot_unsealed(&w), "{id}");
            }
            assert_eq!(updates(&arm), 1, "never resent");
            assert_eq!(
                update_steps(&w, &intent),
                vec![(READER.to_owned(), StepOutcome::Uncertain {})]
            );
        }

        /// Legacy state: an update journaled (by the earlier case-insensitive
        /// admission) under a recased reader ID, settled or uncertain with a
        /// cloud operation, is replayed by a retry naming the reader in any
        /// case: no second update action or dispatch, the endpoint withdrawn
        /// until the fleet is proven.
        #[test]
        fn a_legacy_recased_update_is_replayed_by_any_casing() {
            let ids = reader_aliases();
            for settle in [true, false] {
                let w = world();
                let arm = MockArm::default();
                let (intent, published) = reserved_scale_in(&w, &arm, "scale-in");
                let owner = format!("{}:{T}", crate::server::tenant_provisioning::aca::OWNER_TAG);
                let (legacy, detail) = (&ids[1], sha(b"v1"));
                let Decision::Dispatch(sequence) = w
                    .ops
                    .record(
                        &intent.operation_id,
                        "worker-a",
                        &Action {
                            resource: legacy.clone(),
                            operation: "update-app".into(),
                            request_digest: sha(
                                format!("{owner}\0{legacy}\0update-app\0{detail}").as_bytes()
                            ),
                            destructive: false,
                        },
                    )
                    .unwrap()
                else {
                    panic!("a new step");
                };
                let ops = (&intent.operation_id, "worker-a", sequence);
                if settle {
                    w.ops.settle(ops.0, ops.1, ops.2, "updated").unwrap();
                } else {
                    w.ops.observe(ops.0, ops.1, ops.2, "arm-op-legacy").unwrap();
                }
                for id in [&ids[0], &ids[2]] {
                    let refused = apply_named(&w, &arm, &intent, id, Some(&fleet_at(2, "r0")));
                    assert_eq!(
                        refused.unwrap_err().code,
                        "reader_fleet_not_reduced",
                        "{settle} {id}"
                    );
                    assert_withdrawn(&w, &published);
                }
                let sealed = apply_named(&w, &arm, &intent, &ids[0], Some(&fleet_at(1, "r0")));
                receipt_of(&sealed.unwrap());
                assert_eq!(digest(&w), published);
                assert_eq!(updates(&arm), 0, "{settle}: never resent");
                assert_eq!(
                    update_steps(&w, &intent),
                    vec![(legacy.clone(), settled("updated"))],
                    "{settle}"
                );
            }
        }

        #[test]
        fn a_stale_retirement_plan_never_reserves_after_a_reader_change() {
            for same_route in [false, true] {
                let w = world();
                let arm = MockArm::default();
                let expected = if same_route {
                    with_reader(&w, &arm).1
                } else {
                    activated(&w, &arm).1
                };
                let a = retire_with(&w, "retire-a", &expected);
                plan_only(&w, &arm, &a, None);
                let route = digest(&w);
                let b = readers(&w, "readers-b", present(1, 3));
                let (config, observed) = if same_route {
                    ("v2", fleet_at(1, "r1"))
                } else {
                    ("v1", fleet(1))
                };
                let rb = receipt_of(&add(&w, &arm, &b, config, &observed).unwrap());
                assert_eq!(digest(&w) == route, same_route);
                assert_stale_refused(&w, &arm, &a, None, "retirement_receipt_mismatch");
                // A retirement naming the latest receipt still retires.
                let c = retire_with(&w, "retire-c", &rb);
                let d = driver(&w, &arm, &c);
                d.reserve_retirement(&w.objects, NOW).unwrap();
                let guards = Guards::new(w.memory.clone(), TARGET);
                let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
                assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
            }
        }

        #[test]
        fn a_retirement_reservation_racing_a_reader_change_is_refused_atomically() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            let (_, latest) = with_reader(&w, &arm);
            let a = retire_with(&w, "retire-a", &latest);
            let b = readers(&w, "readers-b", present(1, 3));
            let (bw, barm) = (w.clone(), arm.clone());
            w.memory.hook(Op::Put, CONTROL, move || {
                add(&bw, &barm, &b, "v2", &fleet_at(1, "r1")).unwrap();
            });
            let refused = driver(&w, &arm, &a)
                .reserve_retirement(&w.objects, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "retirement_receipt_mismatch");
            assert!(matches!(
                w.snapshot().lifecycle(T).map(|e| &e.slot),
                Some(Slot::Released { .. })
            ));
        }

        // ----------------- 2e53839d review: fresh eligibility on retry (M1)

        #[test]
        fn a_retried_publication_needs_a_fresh_eligible_observation() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v1"), PinScope::for_test());
            // Eligibility settles; the publication write then fails.
            w.memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&fleet(1)),
                NOW,
            )
            .unwrap_err();
            assert!(steps(&w, &intent).contains(&(
                format!("fleet/{READER}"),
                "eligible".into(),
                settled("eligible")
            )));
            let mut stale = replica("replica-0");
            stale.set_id = BASE.into();
            let cases = [
                (None, "fleet_observation_unavailable"),
                (Some(fleet(3)), "reader_fleet_not_reduced"),
                (
                    Some(FleetObservation::for_test(authority(HEAD, 1), vec![stale])),
                    "replica_ineligible",
                ),
            ];
            for (observed, code) in cases {
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        observed.as_ref(),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, code);
                assert_eq!(digest(&w), before, "{code}");
                assert!(!held_receipt(&w), "{code}");
            }
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&fleet(1)),
                NOW,
            )
            .unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn a_committed_publication_is_recovered_without_a_fresh_observation() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let intent = readers(&w, "readers-1", present(1, 2));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v1"), PinScope::for_test());
            // The endpoint and receipt commit; the seal is lost.
            w.memory
                .fault(Op::Put, "terminal.json", Fault::Before, 0, 1);
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&fleet(1)),
                NOW,
            )
            .unwrap_err();
            assert!(held_receipt(&w));
            let route = digest(&w);
            let calls = arm.calls().len();
            let sealed = d.set_readers(&w.objects, None, None, None, NOW).unwrap();
            receipt_of(&sealed);
            assert_eq!(digest(&w), route);
            assert_eq!(arm.calls().len(), calls);
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        // ------------------------ 2e53839d review: path regressions (M5)

        #[test]
        fn a_dispatched_in_place_update_withdraws_the_endpoint_and_is_cancelled_without_rollback() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let route = digest(&w);
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v2"), PinScope::for_test());
            let refused = d
                .set_readers(&w.objects, Some(&profile), Some(&scope), None, NOW)
                .unwrap_err();
            assert_eq!(refused.code, "fleet_observation_unavailable");
            assert_writer_unchanged(&w, None);
            // ITEM-013: withdrawn, the update can be cancelled; nothing is
            // rolled back and the cancelled seal leaves the endpoint
            // withdrawn (the fleet is unverified).
            request_cancel(&w.ops, &w.objects, &intent, NOW).unwrap();
            d.set_readers(
                &w.objects,
                Some(&profile),
                Some(&scope),
                Some(&fleet_at(2, "r1")),
                NOW,
            )
            .unwrap_err();
            let guards = Guards::new(w.memory.clone(), TARGET);
            d.cleanup(&w.objects, &guards).unwrap();
            let sealed = w.ops.release(&w.objects, &intent, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
            assert_eq!(arm.count(&Verb::Delete), 0);
            assert_eq!(arm.get(READER).unwrap().config_digest, sha(b"v2"));
            assert_writer_unchanged(&w, None);
            // The endpoint returns only with a proven fleet, by a new change.
            let next = readers(&w, "readers-3", present(2, 4));
            add(&w, &arm, &next, "v2", &fleet_at(2, "r2")).unwrap();
            assert_eq!(digest(&w), route);
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn an_unknown_reader_update_stays_unknown_and_is_never_resent() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v2"), PinScope::for_test());
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            arm.script(Begin::Unknown);
            for _ in 0..3 {
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        Some(&fleet_at(2, "r1")),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, "cloud_outcome_unknown");
                assert_eq!(arm.count(&update), 1, "never resent");
                // ITEM-013: withdrawn, and never restored on an unknown.
                assert_writer_unchanged(&w, None);
                assert!(!held_receipt(&w));
            }
        }

        #[test]
        fn a_running_reader_update_is_polled_never_resent() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v2"), PinScope::for_test());
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            arm.script(Begin::ApplyRunning("arm-op-update"));
            arm.polls(running(3));
            let observed = fleet_at(2, "r1");
            let refused = d
                .set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&observed),
                    NOW,
                )
                .unwrap_err();
            assert_eq!(refused.code, "cloud_outcome_unknown");
            assert!(!held_receipt(&w));
            let sealed = d
                .set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&observed),
                    NOW,
                )
                .unwrap();
            receipt_of(&sealed);
            assert_eq!(arm.count(&update), 1);
        }

        /// EPIC-008 ITEM-020: no server-enforced match fences an ACA update
        /// (no `If-Match`/ETag is proven), so with an adapter that cannot
        /// dispatch a new update the driver refuses it before any read,
        /// withdrawal, record or dispatch: the endpoint stays published,
        /// nothing is journaled, and the same change still runs once an
        /// adapter can.
        #[test]
        fn a_new_reader_update_the_adapter_cannot_make_is_refused_unrecorded() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let (profile, scope) = (reader_app("v2"), PinScope::for_test());
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            let (calls, journal) = (arm.calls(), w.ops.journal(&intent.operation_id).unwrap());
            *arm.updates_unproven.lock().unwrap() = true;
            // Any ARM read would fail: the refusal precedes it.
            *arm.read_fails.lock().unwrap() = true;
            for _ in 0..2 {
                let refused = d
                    .set_readers(
                        &w.objects,
                        Some(&profile),
                        Some(&scope),
                        Some(&fleet_at(2, "r1")),
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(refused.code, "update_fence_unproven");
                assert_eq!(arm.calls(), calls);
                assert_eq!(w.ops.journal(&intent.operation_id).unwrap(), journal);
                assert_writer_unchanged(&w, Some(ENDPOINT));
                assert!(!held_receipt(&w));
            }
            *arm.read_fails.lock().unwrap() = false;
            *arm.updates_unproven.lock().unwrap() = false;
            let sealed = d
                .set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&fleet_at(2, "r1")),
                    NOW,
                )
                .unwrap();
            receipt_of(&sealed);
            assert_eq!(arm.count(&update), 1);
        }

        /// EPIC-008 ITEM-020: only a new update is refused. An update
        /// journaled earlier is resumed by its persisted handle and settled
        /// from exact readback, never resent; one with no handle whose
        /// outcome is unknown stays unknown, never reclassified as refused.
        #[test]
        fn a_journaled_reader_update_resumes_when_new_updates_are_unproven() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let (profile, scope) = (reader_app("v2"), PinScope::for_test());
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            let set = |d: &Driver<'_>| {
                d.set_readers(
                    &w.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&fleet_at(2, "r1")),
                    NOW,
                )
            };
            // An unknown outcome with no handle.
            let lost = readers(&w, "readers-2", present(2, 4));
            let d = driver(&w, &arm, &lost);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            arm.script(Begin::Unknown);
            assert_eq!(set(&d).unwrap_err().code, "cloud_outcome_unknown");
            *arm.updates_unproven.lock().unwrap() = true;
            assert_eq!(set(&d).unwrap_err().code, "cloud_outcome_unknown");
            assert_eq!(arm.count(&update), 1, "never resent");
            assert_writer_unchanged(&w, None);
            // A running update with its handle, in a fresh world.
            let w2 = world();
            let arm = MockArm::default();
            with_reader(&w2, &arm);
            let intent = readers(&w2, "readers-2", present(2, 4));
            let d = driver(&w2, &arm, &intent);
            d.reserve_readers(&w2.objects, Some(ENDPOINT), NOW).unwrap();
            let before = arm.polled.lock().unwrap().len();
            arm.script(Begin::ApplyRunning("arm-op-update"));
            arm.polls(running(3));
            let set = |d: &Driver<'_>| {
                d.set_readers(
                    &w2.objects,
                    Some(&profile),
                    Some(&scope),
                    Some(&fleet_at(2, "r1")),
                    NOW,
                )
            };
            assert_eq!(set(&d).unwrap_err().code, "cloud_outcome_unknown");
            *arm.updates_unproven.lock().unwrap() = true;
            receipt_of(&set(&d).unwrap());
            assert_eq!(arm.count(&update), 1);
            let polled = arm.polled.lock().unwrap().split_off(before);
            // Only the persisted handle is followed, past its running polls.
            assert!(!polled.is_empty());
            assert!(polled.iter().all(|polled| polled == "arm-op-update"));
        }

        #[test]
        fn an_overlapping_same_attempt_update_dispatches_once() {
            let w = Arc::new(world());
            let arm = Arc::new(MockArm::default());
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-2", present(2, 4));
            driver(&w, &arm, &intent)
                .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                .unwrap();
            let (bw, barm, bintent) = (w.clone(), arm.clone(), intent.clone());
            // B runs the whole change while A is about to dispatch.
            arm.on_read(move || {
                let sealed = driver(&bw, &barm, &bintent)
                    .set_readers(
                        &bw.objects,
                        Some(&reader_app("v2")),
                        Some(&PinScope::for_test()),
                        Some(&fleet_at(2, "r1")),
                        NOW,
                    )
                    .unwrap();
                receipt_of(&sealed);
            });
            let sealed = driver(&w, &arm, &intent)
                .set_readers(
                    &w.objects,
                    Some(&reader_app("v2")),
                    Some(&PinScope::for_test()),
                    Some(&fleet_at(2, "r1")),
                    NOW,
                )
                .unwrap();
            receipt_of(&sealed);
            let update = Verb::Update {
                config_digest: sha(b"v2"),
            };
            assert_eq!(arm.count(&update), 1);
            assert_writer_unchanged(&w, Some(ENDPOINT));
        }

        #[test]
        fn re_adding_readers_after_removal_reuses_the_stopped_reader_app() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let off = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &off);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            d.set_readers(&w.objects, None, None, None, NOW).unwrap();
            assert_writer_unchanged(&w, None);
            let again = readers(&w, "readers-again", present(1, 2));
            add(&w, &arm, &again, "v1", &fleet_at(1, "r1")).unwrap();
            assert_writer_unchanged(&w, Some(ENDPOINT));
            let reader_puts = arm
                .calls()
                .iter()
                .filter(|c| c.resource == READER && matches!(c.verb, Verb::Put { .. }))
                .count();
            assert_eq!(reader_puts, 1, "the stopped app is reused, not recreated");
            assert_eq!(
                arm.count(&Verb::Update {
                    config_digest: sha(b"v1")
                }),
                1
            );
            assert!(matches!(
                arm.get(READER).unwrap().revisions,
                Revisions::Complete(r) if r.iter().filter(|r| r.active).count() == 1
            ));
        }

        // ------------- EPIC-007 ITEM-018: local runbook regression gaps

        /// A failed replica keeps the change unsealed until an all-healthy
        /// fleet is observed on the same active revision. The fake update is
        /// dispatched once; this does not prove ACA rolls a new revision or
        /// replaces a replica when the desired configuration is unchanged.
        #[test]
        fn a_failed_replica_update_dispatches_once_and_waits_for_a_healthy_fleet() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let before = digest(&w);
            let intent = readers(&w, "replace-1", present(1, 2));
            let observed = |replicas: &[(&str, bool)]| {
                FleetObservation::for_test(
                    authority(HEAD, 1),
                    replicas
                        .iter()
                        .map(|(name, failed)| ReplicaStatus {
                            revision: "r1".into(),
                            failed: *failed,
                            ..replica(name)
                        })
                        .collect(),
                )
            };
            for fleet in [
                observed(&[("replica-0", true)]),
                observed(&[("replica-0", true), ("replica-1", false)]),
            ] {
                let refused = add(&w, &arm, &intent, "v1", &fleet).unwrap_err();
                assert_eq!(refused.code, "replica_ineligible");
                assert!(!held_receipt(&w));
                // ITEM-013: withdrawn while the fleet is unverified.
                assert_writer_unchanged(&w, None);
            }
            add(&w, &arm, &intent, "v1", &observed(&[("replica-9", false)])).unwrap();
            assert_eq!(digest(&w), before);
            assert_writer_unchanged(&w, Some(ENDPOINT));
            assert_eq!(
                arm.count(&Verb::Update {
                    config_digest: sha(b"v1")
                }),
                1,
                "one in-place update, never resent"
            );
            assert_eq!(writer_calls(&arm), 1);
            assert_eq!(arm.count(&Verb::Stop) + arm.count(&Verb::Delete), 0);
        }

        /// Control-side route drift: a route change published outside the
        /// lifecycle (a binding-generation advance through a legacy directory
        /// edit once the slot is released) matches no receipt, so later reader
        /// changes and retirement are refused with no slot and no effect.
        /// Replica-side lag is `replica_ineligible` (above). Only a route equal
        /// to the latest receipt's re-anchors; restoring it here isolates that
        /// check, not an operator procedure for rolling back a deliberate move.
        #[test]
        fn a_route_change_outside_the_lifecycle_refuses_reader_changes_and_retirement() {
            let w = world();
            let arm = MockArm::default();
            let (_, latest) = with_reader(&w, &arm);
            let published = route(&w);
            let publish = |route: Route| {
                w.objects
                    .apply(
                        NOW,
                        &Edit::Directory,
                        Some(&[Route::shared_for_test(OTHER), route]),
                        None,
                    )
                    .unwrap();
            };
            publish(Route {
                binding_generation: published.binding_generation + 1,
                ..published.clone()
            });
            let change = readers(&w, "after-drift", present(1, 2));
            assert_stale_refused(&w, &arm, &change, Some(ENDPOINT), "readers_unanchored");
            let stale = retire_with(&w, "retire-after-drift", &latest);
            assert_stale_refused(&w, &arm, &stale, None, "retirement_receipt_mismatch");
            publish(published);
            let intent = retire_with(&w, "retire-restored", &latest);
            let d = driver(&w, &arm, &intent);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        }

        #[test]
        fn pin_recovery_refuses_while_another_action_is_unknown() {
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            arm.script(Begin::ApplyRunning("arm-op-stop"));
            arm.polls(running(3));
            d.set_readers(&w.objects, None, None, None, NOW)
                .unwrap_err();
            let pin = env
                .sets
                .pin(
                    &env.set_id,
                    "reader-apply:replica-0",
                    PinKind::Operation,
                    NOW - 1,
                )
                .unwrap();
            let refused = d
                .recover_pins(
                    &w.objects,
                    &env.sets,
                    Some(&PinScope::for_test()),
                    Some(&stopped("replica-0")),
                    NOW,
                )
                .unwrap_err();
            assert_eq!(refused.code, "prior_action_unknown");
            assert!(pins(&env).contains(&pin.id));
        }

        #[test]
        fn an_uncertain_pin_release_is_replayed_before_anything_else() {
            let env = crate::server::cloud_recovery::tests::setup();
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let intent = readers(&w, "readers-off", Fleet::Absent {});
            let d = driver(&w, &arm, &intent);
            d.reserve_readers(&w.objects, None, NOW).unwrap();
            let pin = env
                .sets
                .pin(
                    &env.set_id,
                    "reader-apply:replica-0",
                    PinKind::Operation,
                    NOW - 1,
                )
                .unwrap();
            let scope = PinScope::for_test();
            // Every bounded attempt of the release write is lost.
            env.meta.fault(Op::Put, "record.json", Fault::Before, 0, 4);
            d.recover_pins(
                &w.objects,
                &env.sets,
                Some(&scope),
                Some(&stopped("replica-0")),
                NOW,
            )
            .unwrap_err();
            assert!(pins(&env).contains(&pin.id));
            let resource = format!("pin/{}/{}", env.set_id, pin.id);
            assert!(steps(&w, &intent).contains(&(
                resource.clone(),
                "release-pin".into(),
                StepOutcome::Uncertain {}
            )));
            // The replay settles it, then nothing is left to release.
            assert_eq!(
                d.recover_pins(
                    &w.objects,
                    &env.sets,
                    Some(&scope),
                    Some(&stopped("replica-0")),
                    NOW,
                )
                .unwrap(),
                0
            );
            assert!(!pins(&env).contains(&pin.id));
            assert!(steps(&w, &intent).contains(&(
                resource,
                "release-pin".into(),
                settled("released")
            )));
        }

        // ------- e36403e1 review: admin submissions never hold a slot (R1)

        fn cli(w: &World, command: admin::Command) -> Result<serde_json::Value, ApiError> {
            let deployments = admin::Deployments::new(w.memory.clone(), CONTROL, PREFIX);
            admin::run(&deployments, &w.tenants, None, command, NOW)
        }

        /// `vlite-server tenant-deployment readers|retire`: the operation.
        fn cli_submit(w: &World, key: &str, payload: &Payload) -> serde_json::Value {
            let contents: Vec<String> = match payload {
                Payload::SetReaders {
                    fleet: Fleet::Present { .. },
                    ..
                } => [RPROFILE, RULE]
                    .iter()
                    .map(|c| String::from_utf8(c.to_vec()).unwrap())
                    .collect(),
                _ => Vec::new(),
            };
            let request = serde_json::json!({
                "idempotency_key": key, "request": payload, "contents": contents,
            });
            let command = admin::Command::Submit {
                kind: payload.kind(),
                tenant: Some(T.into()),
                request: request.to_string().into_bytes(),
            };
            cli(w, command).unwrap()["operation"].clone()
        }

        /// `vlite-server tenant-deployment status`: the operation.
        fn op_status(w: &World, id: &str) -> serde_json::Value {
            cli(
                w,
                admin::Command::Status {
                    operation: id.into(),
                },
            )
            .unwrap()["operation"]
                .clone()
        }

        /// `vlite-server tenant-deployment cancel` quoting the operation's
        /// current tokens.
        fn cli_cancel(w: &World, id: &str, key: &str) -> Result<serde_json::Value, ApiError> {
            cancel_quoting(w, id, key, &op_status(w, id))
        }

        /// `vlite-server tenant-deployment cancel` quoting `status`'s tokens.
        fn cancel_quoting(
            w: &World,
            id: &str,
            key: &str,
            status: &serde_json::Value,
        ) -> Result<serde_json::Value, ApiError> {
            let request = serde_json::json!({
                "idempotency_key": key,
                "expected_operation_generation": status["operation_generation"],
                "expected_lifecycle_generation": status["lifecycle_generation"],
                "expected_receipt": status["receipt_digest"],
            });
            cli(
                w,
                admin::Command::Act {
                    operation: id.into(),
                    verb: "cancel".into(),
                    request: request.to_string().into_bytes(),
                },
            )
        }

        fn loaded(w: &World, operation: &serde_json::Value) -> Intent {
            w.ops
                .load(operation["operation_id"].as_str().unwrap())
                .unwrap()
                .intent
        }

        /// A fresh reader change and then a retirement naming its receipt
        /// still anchor, reserve and complete.
        fn lifecycle_still_anchors(w: &World, arm: &MockArm, config: &str, revision: &str) {
            let fresh = readers(w, "fresh", present(1, 4));
            let sealed = add(w, arm, &fresh, config, &fleet_at(1, revision)).unwrap();
            let retire = retire_with(w, "fresh-retire", &receipt_of(&sealed));
            let d = driver(w, arm, &retire);
            d.reserve_retirement(&w.objects, NOW).unwrap();
            let guards = Guards::new(w.memory.clone(), TARGET);
            let sealed = d.retire(&w.objects, &guards, NOW).unwrap();
            assert_eq!(sealed.outcome(), &TerminalOutcome::Retired);
        }

        #[test]
        fn admin_reader_and_retirement_submissions_hold_no_slot_and_never_poison_anchoring() {
            for retirement in [false, true] {
                let w = world();
                let arm = MockArm::default();
                let (_, latest) = with_reader(&w, &arm);
                let anchor = released_by(&w);
                let payload = if retirement {
                    Payload::Retire {
                        tenant_id: T.into(),
                        expected_receipt: latest.clone(),
                        reason: "offboarded".into(),
                        data_disposition: DataDisposition::Retain,
                    }
                } else {
                    Payload::SetReaders {
                        tenant_id: T.into(),
                        fleet: present(2, 4),
                    }
                };
                let submitted = cli_submit(&w, "cli-a", &payload);
                assert_eq!(submitted["phase"], "accepted", "{submitted}");
                assert_eq!(submitted["observed"]["reserved"], false);
                // A duplicate submission reserves nothing either.
                let again = cli_submit(&w, "cli-a", &payload);
                assert_eq!(again["operation_id"], submitted["operation_id"]);
                assert_eq!(released_by(&w), anchor, "no planless slot");
                // Nothing is held: cancelling withdraws it (EPIC-005).
                let id = submitted["operation_id"].as_str().unwrap();
                let cancelled = cli_cancel(&w, id, "cancel-a").unwrap();
                assert_eq!(cancelled["operation"]["phase"], "cancelled");
                assert_eq!(released_by(&w), anchor);
                lifecycle_still_anchors(&w, &arm, "v2", "r1");
            }
        }

        #[test]
        fn an_admin_submission_reserved_by_its_planned_actuator_cancels_through_its_plan() {
            let w = world();
            let arm = MockArm::default();
            with_reader(&w, &arm);
            let payload = Payload::SetReaders {
                tenant_id: T.into(),
                fleet: present(2, 4),
            };
            let submitted = cli_submit(&w, "cli-a", &payload);
            let a = loaded(&w, &submitted);
            let d = driver(&w, &arm, &a);
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            // A legitimate same-operation retry keeps its bound slot.
            d.reserve_readers(&w.objects, Some(ENDPOINT), NOW).unwrap();
            let id = a.operation_id.as_str();
            let status = cli(
                &w,
                admin::Command::Status {
                    operation: id.into(),
                },
            )
            .unwrap();
            assert_eq!(status["operation"]["phase"], "reserved");
            let cancelled = cli_cancel(&w, id, "cancel-a").unwrap();
            assert_eq!(cancelled["operation"]["phase"], "cancelled");
            assert_eq!(released_by(&w).as_deref(), Some(id));
            // The cancelled anchor hops through A's plan: no poisoning.
            lifecycle_still_anchors(&w, &arm, "v2", "r1");
        }

        #[test]
        fn a_duplicate_admin_submission_of_a_stale_plan_takes_no_slot() {
            for same_route in [false, true] {
                let w = world();
                let arm = MockArm::default();
                if same_route {
                    with_reader(&w, &arm);
                } else {
                    activated(&w, &arm);
                }
                let payload = Payload::SetReaders {
                    tenant_id: T.into(),
                    fleet: present(2, 4),
                };
                let a = loaded(&w, &cli_submit(&w, "cli-a", &payload));
                plan_only(&w, &arm, &a, Some(ENDPOINT));
                let route = digest(&w);
                let b = readers(&w, "readers-b", present(1, 3));
                let observed = if same_route {
                    fleet_at(1, "r1")
                } else {
                    fleet(1)
                };
                add(&w, &arm, &b, "v2", &observed).unwrap();
                assert_eq!(digest(&w) == route, same_route);
                let again = cli_submit(&w, "cli-a", &payload);
                assert_eq!(again["observed"]["reserved"], false, "{again}");
                assert_stale_refused(&w, &arm, &a, Some(ENDPOINT), "readers_unanchored");
                // EPIC-005: withdrawn, so its stale plan can never reserve.
                let cancelled = cli_cancel(&w, &a.operation_id, "cancel-a").unwrap();
                assert_eq!(cancelled["operation"]["phase"], "cancelled");
                let revision = if same_route { "r2" } else { "r1" };
                lifecycle_still_anchors(&w, &arm, "v3", revision);
            }
        }

        // ------------ EPIC-005: withdrawing an unreserved operation (R1)

        /// A reader change (2..=4) or a retirement naming `latest`,
        /// submitted through the admin CLI: it holds no slot.
        fn submitted(w: &World, retirement: bool, latest: &str) -> Intent {
            let payload = if retirement {
                Payload::Retire {
                    tenant_id: T.into(),
                    expected_receipt: latest.into(),
                    reason: "offboarded".into(),
                    data_disposition: DataDisposition::Retain,
                }
            } else {
                Payload::SetReaders {
                    tenant_id: T.into(),
                    fleet: present(2, 4),
                }
            };
            loaded(w, &cli_submit(w, "cli-a", &payload))
        }

        /// The operation's plan-anchored reservation by actuator `d`.
        fn reserve_as(w: &World, d: &Driver<'_>, intent: &Intent) -> Result<(), ApiError> {
            match intent.kind() {
                Kind::Retire => d.reserve_retirement(&w.objects, NOW),
                _ => d.reserve_readers(&w.objects, Some(ENDPOINT), NOW),
            }
        }

        fn reserve_own(w: &World, arm: &MockArm, intent: &Intent) -> Result<(), ApiError> {
            reserve_as(w, &driver(w, arm, intent), intent)
        }

        /// Cancelling a reader change or retirement that holds no slot
        /// withdraws it: replays answer the same, and neither a retry nor a
        /// restarted actuator ever reserves or acts for it. The tenant's
        /// anchor and route are untouched.
        #[test]
        fn cancelling_an_unreserved_reader_or_retirement_withdraws_it_for_good() {
            for (retirement, planned) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let w = world();
                let arm = MockArm::default();
                let (_, latest) = with_reader(&w, &arm);
                let (anchor, route) = (released_by(&w), digest(&w));
                let a = submitted(&w, retirement, &latest);
                if planned {
                    plan_only(&w, &arm, &a, (!retirement).then_some(ENDPOINT));
                }
                let guards = Guards::new(w.memory.clone(), TARGET);
                let (calls, guard) = (arm.calls().len(), guards.current().unwrap());
                let id = a.operation_id.as_str();
                let before = op_status(&w, id);
                let cancelled = cancel_quoting(&w, id, "cancel-a", &before).unwrap();
                assert_eq!(cancelled["operation"]["phase"], "cancelled", "{cancelled}");
                assert_eq!(cancelled["operation"]["observed"]["reserved"], false);
                assert_eq!(
                    (released_by(&w), digest(&w)),
                    (anchor.clone(), route.clone())
                );
                // A replay answers the same; a new action finds it ended.
                let replayed = cancel_quoting(&w, id, "cancel-a", &before).unwrap();
                assert_eq!(replayed, cancelled);
                let ended = cli_cancel(&w, id, "cancel-b").unwrap_err();
                assert_eq!(ended.code, "operation_terminal");
                // Its actuator retried, then restarted: never a slot or an effect.
                let stopped = ActuatorStopped::proven_for_test("worker-a", 1);
                for (attempt, prior) in [("worker-a", None), ("worker-b", Some(&stopped))] {
                    let d = Driver::new(&w.ops, &arm, &a, attempt, prior, 3).unwrap();
                    let refused = reserve_as(&w, &d, &a).unwrap_err();
                    assert_eq!(refused.code, "operation_terminal", "{attempt}");
                    let sealed = if retirement {
                        d.retire(&w.objects, &guards, NOW)
                    } else {
                        d.set_readers(
                            &w.objects,
                            Some(&reader_app("v9")),
                            Some(&PinScope::for_test()),
                            Some(&fleet(1)),
                            NOW,
                        )
                    }
                    .unwrap();
                    assert_eq!(sealed.outcome(), &TerminalOutcome::Cancelled);
                }
                assert_eq!(arm.calls().len(), calls, "no cloud effect");
                assert_eq!(guards.current().unwrap(), guard, "no guard write");
                assert_eq!((released_by(&w), digest(&w)), (anchor, route));
                lifecycle_still_anchors(&w, &arm, "v2", "r1");
            }
        }

        /// A withdrawal and the operation's own planned reservation commit
        /// through the same control-state CAS, so exactly one wins. Cancel
        /// first: the reservation is refused and nothing acts. Reserve first:
        /// the cancel goes through the reservation's plan and the slot is
        /// released by it, as for any reserved operation.
        #[test]
        fn a_withdrawal_racing_the_reservation_has_exactly_one_winner() {
            for (retirement, cancel_first) in
                [(false, true), (false, false), (true, true), (true, false)]
            {
                let w = Arc::new(world());
                let arm = Arc::new(MockArm::default());
                let (_, latest) = with_reader(&w, &arm);
                let anchor = released_by(&w);
                let a = submitted(&w, retirement, &latest);
                let guards = Guards::new(w.memory.clone(), TARGET);
                let (calls, guard) = (arm.calls().len(), guards.current().unwrap());
                let id = a.operation_id.as_str();
                let (bw, barm, ba) = (w.clone(), arm.clone(), a.clone());
                if cancel_first {
                    // The cancel commits between the reservation's read and write.
                    w.memory.hook(Op::Put, CONTROL, move || {
                        let cancelled = cli_cancel(&bw, &ba.operation_id, "cancel-a").unwrap();
                        assert_eq!(cancelled["operation"]["phase"], "cancelled");
                    });
                    let refused = reserve_own(&w, &arm, &a).unwrap_err();
                    assert_eq!(refused.code, "operation_terminal");
                    assert_eq!(released_by(&w), anchor, "no slot was taken");
                    assert!(w.snapshot().withdrawn(T, id));
                } else {
                    // The reservation commits between the cancel's read and write.
                    w.memory.hook(Op::Put, CONTROL, move || {
                        reserve_own(&bw, &barm, &ba).unwrap();
                    });
                    let cancelled = cli_cancel(&w, id, "cancel-a").unwrap();
                    assert_eq!(cancelled["operation"]["phase"], "cancelled", "{cancelled}");
                    assert_eq!(released_by(&w).as_deref(), Some(id), "released by its plan");
                    assert!(!w.snapshot().withdrawn(T, id), "never marked withdrawn");
                }
                assert_eq!(op_status(&w, id)["phase"], "cancelled");
                let retried = reserve_own(&w, &arm, &a).unwrap_err();
                assert_eq!(retried.code, "operation_terminal");
                assert_eq!(arm.calls().len(), calls, "no cloud effect");
                assert_eq!(guards.current().unwrap(), guard, "no guard write");
                lifecycle_still_anchors(&w, &arm, "v2", "r1");
            }
        }

        /// The withdrawal, not the journal, is the boundary: once it is
        /// published the reservation is refused even though sealing failed,
        /// and an actuator of the operation still acts on nothing. The same
        /// cancel, replayed, seals it.
        #[test]
        fn an_unsealed_withdrawal_already_refuses_the_reservation() {
            for retirement in [false, true] {
                let w = world();
                let arm = MockArm::default();
                let (_, latest) = with_reader(&w, &arm);
                let anchor = released_by(&w);
                let a = submitted(&w, retirement, &latest);
                let guards = Guards::new(w.memory.clone(), TARGET);
                let (calls, guard) = (arm.calls().len(), guards.current().unwrap());
                let id = a.operation_id.as_str();
                let before = op_status(&w, id);
                w.memory.fault(Op::Put, "journal.json", Fault::Before, 0, 1);
                let lost = cancel_quoting(&w, id, "cancel-a", &before).unwrap_err();
                assert_eq!(lost.code, "operation_indeterminate");
                let status = op_status(&w, id);
                assert_eq!(status["phase"], "cancelling", "{status}");
                assert_eq!(status["observed"]["cancellation_requested"], true);
                assert_eq!(status["observed"]["reserved"], false);
                // Its plan settles, but it reserves nothing and acts on nothing.
                let d = driver(&w, &arm, &a);
                let refused = reserve_as(&w, &d, &a).unwrap_err();
                assert_eq!(refused.code, "operation_terminal");
                if retirement {
                    let unverified = d.retire(&w.objects, &guards, NOW).unwrap_err();
                    assert_eq!(unverified.code, "retirement_unverified");
                } else {
                    d.set_readers(
                        &w.objects,
                        Some(&reader_app("v9")),
                        Some(&PinScope::for_test()),
                        Some(&fleet(1)),
                        NOW,
                    )
                    .unwrap_err();
                }
                assert_eq!(arm.calls().len(), calls, "no cloud effect");
                assert_eq!(guards.current().unwrap(), guard, "no guard write");
                assert_eq!(released_by(&w), anchor, "no slot was taken");
                let cancelled = cancel_quoting(&w, id, "cancel-a", &before).unwrap();
                assert_eq!(cancelled["operation"]["phase"], "cancelled", "{cancelled}");
                assert_eq!(released_by(&w), anchor);
                lifecycle_still_anchors(&w, &arm, "v2", "r1");
            }
        }

        /// A slot held without plan binding (only a test fixture or state
        /// persisted by EPIC-002 through e36403e1 admin submissions can hold one)
        /// never passes as this operation's planned reservation. Its cancel
        /// leaves no plan to hop through, so later changes stay refused:
        /// fail closed, never repaired.
        #[test]
        fn a_slot_held_without_its_plan_route_is_refused_and_fails_closed() {
            let w = world();
            let arm = MockArm::default();
            activated(&w, &arm);
            let a = readers(&w, "readers-a", present(1, 2));
            plan_only(&w, &arm, &a, Some(ENDPOINT));
            let b = readers(&w, "readers-b", present(1, 2));
            add(&w, &arm, &b, "v1", &fleet(1)).unwrap();
            reserve(&w.ops, &w.objects, &a, NOW).unwrap();
            let calls = arm.calls().len();
            let d = driver(&w, &arm, &a);
            assert_eq!(
                d.reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                    .unwrap_err()
                    .code,
                "readers_unanchored"
            );
            d.set_readers(
                &w.objects,
                Some(&reader_app("v9")),
                Some(&PinScope::for_test()),
                Some(&fleet(1)),
                NOW,
            )
            .unwrap_err();
            assert_eq!(arm.calls().len(), calls, "no reader app effect");
            request_cancel(&w.ops, &w.objects, &a, NOW).unwrap();
            w.ops.release(&w.objects, &a, NOW).unwrap();
            let fresh = readers(&w, "fresh", present(1, 3));
            assert_eq!(
                driver(&w, &arm, &fresh)
                    .reserve_readers(&w.objects, Some(ENDPOINT), NOW)
                    .unwrap_err()
                    .code,
                "readers_unanchored"
            );
        }

        fn pins(env: &crate::server::cloud_recovery::tests::Env) -> Vec<String> {
            env.sets
                .list()
                .unwrap()
                .sets
                .into_iter()
                .filter_map(|s| s.record)
                .flat_map(|r| r.pins)
                .map(|p| p.id)
                .collect()
        }
    }
}

// ------------------------------------------------------------- EPIC-008

mod epic_008 {
    //! design-tenant-provisioning EPIC-008: a create operation's retained
    //! writer profile, read by `Profile::resolve` under the strict
    //! deployment profile schema. Nothing is dispatched to any cloud.
    use super::*;
    use aca::{BudgetApproval, Demand, Ownership, Preflighted, Profile, Qualification, QuotaProof};

    const SCOPE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App";
    /// The approved example: the existing environment and the tenant's
    /// storage are verified, the writer app is owned.
    const EXAMPLE: &str = r#"{"resources":[
 {"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","ownership":"verified","body":{"location":"westus2"}},
 {"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env/storages/tenant-a-data","ownership":"verified","body":{"properties":{"azureFile":{"accountName":"acct","shareName":"tenant-a","accessMode":"ReadWrite"}}}},
 {"id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-a-writer","ownership":"owned","body":{"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}}}
]}"#;
    const SCHEMA: &str = "writer profile does not match the deployment profile schema";
    const CASE: &str = "a writer profile body spells a key the schema reads in another letter case";
    const SINGLE: &str = "every container app must use activeRevisionsMode Single";
    const REPLICAS: &str = "an owned container app needs an integral maxReplicas of at least 1";
    const CONTAINERS: &str = "an owned container app needs at least one container";
    const CPU: &str = "every container needs a positive cpu with at most 3 decimals";
    const MEMORY: &str = "every container needs a positive memory of whole MiB in Gi";
    const RANGE: &str = "the writer profile's peak demand is out of range";

    fn example() -> Value {
        serde_json::from_str(EXAMPLE).unwrap()
    }

    fn id(path: &str) -> String {
        format!("{SCOPE}/{path}")
    }

    /// A stored create operation whose writer profile is `bytes`, loaded.
    fn loaded(bytes: &[u8]) -> Loaded {
        let ops = Operations::new(Arc::new(Memory::default()), PREFIX);
        let contents = [bytes.to_vec(), INIT.to_vec()];
        let payload = submission(bytes);
        let intent = ops
            .accept(ADMIN, KEY, &payload, &contents, NOW)
            .unwrap()
            .intent;
        ops.load(&intent.operation_id).unwrap()
    }

    fn submission(bytes: &[u8]) -> Payload {
        let mut payload = create_with("contoso", &sha(bytes));
        let Ok(document) = serde_json::from_slice::<Value>(bytes) else {
            return payload;
        };
        let Some(entries) = document["resources"].as_array() else {
            return payload;
        };
        let resources = entries
            .iter()
            .map(|entry| entry["id"].as_str().unwrap().to_owned())
            .collect();
        let Payload::Create {
            resources: accepted,
            ..
        } = &mut payload
        else {
            unreachable!()
        };
        *accepted = resources;
        payload
    }

    fn resolve(profile: &Value) -> Result<Profile, ApiError> {
        Profile::parse(&serde_json::to_vec(profile).unwrap())
    }

    #[test]
    fn create_checks_the_writer_profile_before_retaining_any_input() {
        let w = world();
        let mut profile = example();
        container(&mut profile)["args"] = json!(["--token", "fixture-only"]);
        let bytes = serde_json::to_vec(&profile).unwrap();
        for denied in [
            bytes.as_slice(),
            br#"{"a":{"args":["--token","fixture-only"],"args":[]}}"#,
            br#"{"broken":"#,
        ] {
            let payload = submission(denied);
            let err = w
                .ops
                .accept(ADMIN, KEY, &payload, &[INIT.to_vec(), denied.to_vec()], NOW)
                .unwrap_err();
            assert_eq!(
                (err.status, err.code),
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "operation_request_invalid"
                )
            );
            assert!(!err.message.contains("fixture-only"));
            assert!(prefixed(&w.memory).is_empty());
        }
        container(&mut profile)["args"] = json!(["--token-file", "/run/secrets/admin-token"]);
        let bytes = serde_json::to_vec_pretty(&profile).unwrap();
        let payload = submission(&bytes);
        let accepted = w
            .ops
            .accept(ADMIN, KEY, &payload, &[INIT.to_vec(), bytes.clone()], NOW)
            .unwrap();
        assert_eq!(
            w.ops.load(&accepted.intent.operation_id).unwrap().contents[&sha(&bytes)],
            bytes
        );
    }

    #[test]
    fn create_checks_configured_seed_inputs_before_retaining_any_input() {
        let mut profile = example();
        profile["seed_configuration"] = json!({"dimensions": 2, "encryption": {"mode": "secret_reference", "secretRef": "seed-key@3"}});
        let bytes = serde_json::to_vec(&profile).unwrap();
        let cases = [
            (
                INIT,
                vec!["seed-key@3".to_owned()],
                "only the initialization manifest {\"mode\":\"empty\"} is supported",
            ),
            (
                br#"{"mode":"empty"}"#.as_slice(),
                vec!["other-key@3".to_owned()],
                "seed encryption secret version must occur once in the create intent",
            ),
            (
                br#"{"mode":"empty"}"#.as_slice(),
                vec!["seed-key@3".to_owned(), "seed-key@3".to_owned()],
                "seed encryption secret version must occur once in the create intent",
            ),
        ];
        for (initialization, secret_versions, message) in cases {
            let w = world();
            let mut payload = submission(&bytes);
            let Payload::Create {
                initialization: accepted_initialization,
                secret_versions: accepted_secret_versions,
                ..
            } = &mut payload
            else {
                unreachable!()
            };
            *accepted_initialization = sha(initialization);
            *accepted_secret_versions = secret_versions;

            let error = w
                .ops
                .accept(
                    ADMIN,
                    KEY,
                    &payload,
                    &[initialization.to_vec(), bytes.clone()],
                    NOW,
                )
                .unwrap_err();
            assert_eq!(error.code, "seed_configuration_unsupported");
            assert_eq!(error.message, message);
            assert!(prefixed(&w.memory).is_empty());
        }
    }

    #[test]
    fn create_rejects_inventory_mismatches_before_retaining_inputs() {
        let bytes = EXAMPLE.as_bytes();
        let mut payload = submission(bytes);
        let Payload::Create { resources, .. } = &mut payload else {
            unreachable!()
        };
        let expected = resources.clone();
        let inventories = [
            expected[..expected.len() - 1].to_vec(),
            [
                expected.clone(),
                vec![
                    "/subscriptions/s/resourceGroups/g/providers/Microsoft.App/containerApps/extra"
                        .into(),
                ],
            ]
            .concat(),
            [expected.clone(), vec![expected[0].clone()]].concat(),
        ];
        for inventory in inventories {
            let w = world();
            let mut request = payload.clone();
            let Payload::Create { resources, .. } = &mut request else {
                unreachable!()
            };
            *resources = inventory;
            let error = w
                .ops
                .accept(ADMIN, KEY, &request, &[INIT.to_vec(), bytes.to_vec()], NOW)
                .unwrap_err();
            assert_eq!(error.code, "profile_resource_mismatch");
            assert!(prefixed(&w.memory).is_empty());
        }

        let w = world();
        let mut case_variant = payload;
        let Payload::Create { resources, .. } = &mut case_variant else {
            unreachable!()
        };
        for id in resources {
            *id = id.to_ascii_uppercase();
        }
        assert!(
            w.ops
                .accept(
                    ADMIN,
                    KEY,
                    &case_variant,
                    &[INIT.to_vec(), bytes.to_vec()],
                    NOW,
                )
                .is_ok()
        );
    }

    #[test]
    fn named_credentials_are_refused_before_storage_and_on_recovery() {
        for setting in [
            json!({"access_token": "fixture-only"}),
            json!({"refreshToken": "fixture-only"}),
            json!({"apiKey": "fixture-only"}),
            json!({"API-KEY": "fixture-only"}),
            json!({"args": ["VLITE_ENCRYPTION_KEY=fixture-only"]}),
            json!({"command": ["env", "VLITE_ENCRYPTION_KEY_HEX=fixture-only"]}),
        ] {
            let w = world();
            let mut profile = example();
            writer(&mut profile)["properties"]["nested"] = json!([setting]);
            let bytes = serde_json::to_vec(&profile).unwrap();
            let digest = sha(&bytes);
            let payload = submission(&bytes);
            let contents = [INIT.to_vec(), bytes.clone()];
            let err = w
                .ops
                .accept(ADMIN, KEY, &payload, &contents, NOW)
                .unwrap_err();
            assert_eq!(err.code, "operation_request_invalid");
            assert!(!err.message.contains("fixture-only"));
            assert!(prefixed(&w.memory).is_empty());

            // Install an exact pre-screening record. An idempotent retry still
            // finds it, but it cannot be resolved for use by the worker.
            let mut intent = w.accept(KEY, &create_payload("contoso")).unwrap().intent;
            intent.request_digest = sha(&serde_json::to_vec(&payload).unwrap());
            intent.payload = payload.clone();
            intent.contents = vec![sha(INIT), digest.clone()];
            intent.contents.sort();
            w.memory.set_raw(&w.ops.content_name(&digest), &bytes);
            let name = w.ops.name(&intent.operation_id, "intent.json");
            w.memory
                .set_raw(&name, &serde_json::to_vec(&intent).unwrap());
            let before = w.ops.get(&name).unwrap();
            assert!(
                w.ops
                    .accept(ADMIN, KEY, &payload, &contents, NOW)
                    .unwrap()
                    .duplicate
            );
            assert_eq!(w.ops.get(&name).unwrap(), before);
            let historical = w.ops.load(&intent.operation_id).unwrap();
            refused_with(
                Profile::resolve(&historical),
                "writer profile bodies must not carry secret material",
            );
        }
    }

    #[track_caller]
    fn refused_with(result: Result<Profile, ApiError>, message: &str) {
        let error = result.unwrap_err();
        assert_eq!(
            (error.status, error.code, error.message.as_str()),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "operation_request_invalid",
                message
            )
        );
    }

    /// The example with `change` applied is refused with `message`.
    #[track_caller]
    fn refused(change: impl FnOnce(&mut Value), message: &str) {
        let mut profile = example();
        change(&mut profile);
        refused_with(resolve(&profile), message);
    }

    /// The example with `change` applied resolves.
    #[track_caller]
    fn resolves(change: impl FnOnce(&mut Value)) -> Profile {
        let mut profile = example();
        change(&mut profile);
        resolve(&profile).unwrap()
    }

    /// The owned writer app's body.
    fn writer(profile: &mut Value) -> &mut Value {
        &mut profile["resources"][2]["body"]
    }

    fn template(profile: &mut Value) -> &mut Value {
        &mut writer(profile)["properties"]["template"]
    }

    fn container(profile: &mut Value) -> &mut Value {
        &mut template(profile)["containers"][0]
    }

    fn push(profile: &mut Value, resource: Value) {
        profile["resources"].as_array_mut().unwrap().push(resource);
    }

    fn remove(value: &mut Value, key: &str) {
        value.as_object_mut().unwrap().remove(key).unwrap();
    }

    // ITEM-012 (offline): the reader profile contract. Isolation is never
    // inferred from a name, so a reader names no environment storage, and
    // (the delivery slice) only its owned app may declare volumes or mounts:
    // exactly the reader layout's EmptyDir and one secret generation.

    const STORAGE: &str = "a reader profile must not name environment storage";
    const MOUNTS: &str = "a reader profile may declare only its owned app's replica-local EmptyDir, one generation of the reader layout's ACA secret file projections and, optionally, that generation's startup token volume";
    const ONE_APP: &str = "a reader profile owns exactly one app";
    const SEED_CONFIG: &str = "a reader profile must not specify seed configuration";

    /// The example without its storage, owning a reader app instead.
    fn reader_example() -> Value {
        let mut profile = example();
        profile["resources"].as_array_mut().unwrap().remove(1);
        profile["resources"][1]["id"] = json!(id("containerApps/tenant-a-reader"));
        profile
    }

    fn reader_template(profile: &mut Value) -> &mut Value {
        &mut profile["resources"][1]["body"]["properties"]["template"]
    }

    #[track_caller]
    fn reader_refused(profile: &Value, message: &str) {
        let profile = resolve(profile).unwrap();
        let error = profile.reader().unwrap_err();
        assert_eq!(
            (error.status, error.code, error.message.as_str()),
            (StatusCode::BAD_REQUEST, "reader_profile_invalid", message)
        );
    }

    #[test]
    fn a_storage_free_reader_profile_names_its_one_owned_app() {
        let profile = resolve(&reader_example()).unwrap();
        let reader = profile.reader().unwrap();
        assert_eq!(
            (reader.resource.as_str(), reader.app, reader.ownership),
            (
                id("containerApps/tenant-a-reader").as_str(),
                true,
                Ownership::Owned
            )
        );
        // A verified app without volumes (even the singleton) may be named.
        let mut verified = reader_example();
        push(
            &mut verified,
            json!({
                "id": id("containerApps/vlite-app"),
                "ownership": "verified",
                "body": {"properties": {"configuration": {"activeRevisionsMode": "Single"}}}
            }),
        );
        let profile = resolve(&verified).unwrap();
        assert_eq!(
            profile.reader().unwrap().resource,
            id("containerApps/tenant-a-reader")
        );
    }

    #[test]
    fn a_reader_profile_does_not_specify_writer_seed_configuration() {
        let mut profile = reader_example();
        profile["seed_configuration"] = json!({"dimensions": 2, "encryption": {"mode": "none"}});
        reader_refused(&profile, SEED_CONFIG);
    }

    #[test]
    fn a_reader_profile_never_names_environment_storage() {
        // The writer example is a valid create profile, never a reader one.
        Profile::resolve(&loaded(EXAMPLE.as_bytes())).unwrap();
        let mut writer_as_reader = example();
        writer_as_reader["resources"][2]["id"] = json!(id("containerApps/tenant-a-reader"));
        reader_refused(&writer_as_reader, STORAGE);
        // Any storage name or spelling: names never prove isolation.
        for storage in [
            "managedEnvironments/vlite-env/storages/tenant-a-reader-cache",
            "managedEnvironments/vlite-env/storages/vlite-data",
            "managedEnvironments/other-env/STORAGES/scratch",
        ] {
            let mut profile = reader_example();
            push(
                &mut profile,
                json!({
                    "id": id(storage),
                    "ownership": "verified",
                    "body": {"properties": {"azureFile": {"accountName": "acct", "shareName": "s", "accessMode": "ReadOnly"}}}
                }),
            );
            reader_refused(&profile, STORAGE);
        }
    }

    #[test]
    fn a_reader_profile_declares_no_volume_or_volume_mount() {
        let init = json!([{
            "name": "init",
            "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "resources": {"cpu": 0.25, "memory": "0.5Gi"},
            "volumeMounts": [{"volumeName": "data", "mountPath": "/data"}]
        }]);
        type Change = Box<dyn Fn(&mut Value)>;
        let cases: Vec<Change> = vec![
            Box::new(|p| {
                reader_template(p)["volumes"] = json!([{"name": "data", "storageType": "AzureFile", "storageName": "tenant-a-reader-cache"}]);
            }),
            Box::new(|p| {
                reader_template(p)["volumes"] =
                    json!([{"name": "scratch", "storageType": "EmptyDir"}]);
            }),
            Box::new(|p| reader_template(p)["volumes"] = json!([])),
            Box::new(|p| reader_template(p)["Volumes"] = json!(null)),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"] =
                    json!([{"volumeName": "data", "mountPath": "/data"}]);
            }),
            Box::new(|p| reader_template(p)["containers"][0]["VOLUMEMOUNTS"] = json!([])),
            Box::new(move |p| reader_template(p)["initContainers"] = init.clone()),
            Box::new(|p| {
                push(
                    p,
                    json!({
                        "id": id("containerApps/vlite-app"),
                        "ownership": "verified",
                        "body": {"properties": {
                            "configuration": {"activeRevisionsMode": "Single"},
                            "template": {"volumes": [{"name": "data", "storageType": "AzureFile", "storageName": "vlite-data"}]}
                        }}
                    }),
                );
            }),
        ];
        for change in cases {
            let mut profile = reader_example();
            change(&mut profile);
            reader_refused(&profile, MOUNTS);
        }
    }

    // The reader delivery slice (offline, supersedes the all-volumes
    // prohibition above for the owned reader app only): exactly the reader
    // layout `templates.ps1` generated before W-AUTH (batch 74), one
    // replica-local EmptyDir and one generation of existing ACA secret file
    // projections.

    /// The reader example declaring the layout at secret generation `g`.
    fn delivered_reader(g: u64) -> Value {
        let mut profile = reader_example();
        let (volumes, mounts) = aca::delivery_for_test(g);
        reader_template(&mut profile)["volumes"] = volumes;
        reader_template(&mut profile)["containers"][0]["volumeMounts"] = mounts;
        profile
    }

    fn parse_reader(profile: &Value) -> Result<Profile, ApiError> {
        Profile::parse_reader(&serde_json::to_vec(profile).unwrap())
    }

    #[track_caller]
    fn undelivered(profile: &Value) {
        let error = parse_reader(profile)
            .and_then(|p| p.reader().map(|_| ()))
            .unwrap_err();
        assert_eq!(
            (error.status, error.code, error.message.as_str()),
            (StatusCode::BAD_REQUEST, "reader_profile_invalid", MOUNTS)
        );
    }

    #[test]
    fn a_reader_profile_declares_exactly_its_layout_of_one_secret_generation() {
        let profile = delivered_reader(3);
        // The writer screen still refuses the `secrets` projection list.
        refused_with(
            resolve(&profile),
            "writer profile bodies must not carry secret material",
        );
        let parsed = parse_reader(&profile).unwrap();
        let reader = parsed.reader().unwrap();
        let body = &parsed.bodies()[&reader.resource];
        let delivery = aca::reader_delivery(body).unwrap().unwrap();
        assert_eq!(delivery.generation, 3);
        let expected: Vec<(String, String)> = [
            ("archive-target-g3", "/run/vlite/archive-target.json"),
            ("backend-trust-g3", "/run/vlite/trust.json"),
            ("control-target-g3", "/run/vlite/control-target.json"),
            ("reader-config-g3", "/run/vlite/reader.json"),
            ("verify-g3", "/run/vlite/public-keys.json"),
        ]
        .map(|(r, p)| (r.to_owned(), p.to_owned()))
        .to_vec();
        assert_eq!(delivery.projections, expected);
        // The retained body (and so its digest) is kept exactly as given.
        assert_eq!(body, &profile["resources"][1]["body"]);
        // Without declarations there is no delivery, and the strict reader
        // parser still accepts the storage-free example.
        let bare = parse_reader(&reader_example()).unwrap();
        let resource = bare.reader().unwrap().resource.clone();
        assert_eq!(
            aca::reader_delivery(&bare.bodies()[&resource]).unwrap(),
            None
        );
        // The highest generation whose secret names fit the supported
        // 20 characters is one generation; the next is refused, not renamed.
        parse_reader(&delivered_reader(9999))
            .unwrap()
            .reader()
            .unwrap();
        assert_eq!(
            parse_reader(&delivered_reader(10000)).unwrap_err().code,
            "reader_profile_invalid"
        );
    }

    /// The layout `New-VLiteHaReaderTemplate` generated before W-AUTH (batch
    /// 74; projections in its `Sort-Object` order) is the accepted one, byte
    /// for byte. The current template adds its startup-token volume and
    /// mount (`aca::reader_token_layout`, R-WAUTH-READER-ADOPTION), pinned to
    /// `tests/fixtures/ha/reader-template-g7.json` in reader_inputs tests.
    #[test]
    fn the_generated_reader_template_layout_is_the_accepted_layout() {
        let volumes: Value = serde_json::from_str(aca::GENERATED_READER_VOLUMES).unwrap();
        let mounts: Value = serde_json::from_str(aca::GENERATED_READER_MOUNTS).unwrap();
        assert_eq!(aca::delivery_for_test(7), (volumes.clone(), mounts.clone()));
        let mut profile = reader_example();
        reader_template(&mut profile)["volumes"] = volumes;
        reader_template(&mut profile)["containers"][0]["volumeMounts"] = mounts;
        let parsed = parse_reader(&profile).unwrap();
        let reader = parsed.reader().unwrap();
        let body = &parsed.bodies()[&reader.resource];
        assert_eq!(body, &profile["resources"][1]["body"]);
        let delivery = aca::reader_delivery(body).unwrap().unwrap();
        assert_eq!(delivery.generation, 7);
        let expected: Vec<(String, String)> = [
            ("archive-target-g7", "/run/vlite/archive-target.json"),
            ("backend-trust-g7", "/run/vlite/trust.json"),
            ("control-target-g7", "/run/vlite/control-target.json"),
            ("reader-config-g7", "/run/vlite/reader.json"),
            ("verify-g7", "/run/vlite/public-keys.json"),
        ]
        .map(|(r, p)| (r.to_owned(), p.to_owned()))
        .to_vec();
        assert_eq!(delivery.projections, expected);
    }

    #[test]
    fn any_other_reader_volume_mount_or_source_is_refused() {
        fn secrets(p: &mut Value) -> &mut Vec<Value> {
            reader_template(p)["volumes"][0]["secrets"]
                .as_array_mut()
                .unwrap()
        }
        type Change = Box<dyn Fn(&mut Value)>;
        let cases: Vec<Change> = vec![
            // Mixed, zero, leading-zero, missing or non-numeric generations.
            Box::new(move |p| secrets(p)[1]["secretRef"] = json!("backend-trust-g4")),
            Box::new(move |p| {
                for s in secrets(p).iter_mut() {
                    let name = s["secretRef"].as_str().unwrap().replace("-g3", "-g0");
                    s["secretRef"] = json!(name);
                }
            }),
            Box::new(move |p| {
                for s in secrets(p).iter_mut() {
                    let name = s["secretRef"].as_str().unwrap().replace("-g3", "-g03");
                    s["secretRef"] = json!(name);
                }
            }),
            Box::new(move |p| secrets(p)[0]["secretRef"] = json!("archive-target")),
            Box::new(move |p| secrets(p)[0]["secretRef"] = json!("archive-target-g")),
            Box::new(move |p| secrets(p)[0]["secretRef"] = json!("archive-target-g3x")),
            Box::new(move |p| secrets(p)[0]["secretRef"] = json!("archive-target-g+3")),
            Box::new(move |p| {
                secrets(p)[0]["secretRef"] = json!("archive-target-g99999999999999999999")
            }),
            // Unknown, recased or writer-owned sources.
            Box::new(move |p| secrets(p)[4]["secretRef"] = json!("admin-token-g3")),
            Box::new(move |p| secrets(p)[4]["secretRef"] = json!("Verify-g3")),
            Box::new(move |p| secrets(p)[0]["secretRef"] = json!("archive-key-g3")),
            // A path that is not the layout's, or swapped projections.
            Box::new(move |p| secrets(p)[3]["path"] = json!("reader-apply.json")),
            Box::new(move |p| secrets(p)[3]["path"] = json!("../reader.json")),
            Box::new(move |p| secrets(p).swap(1, 3)),
            // Missing, duplicated or extra projections or keys.
            Box::new(move |p| {
                secrets(p).pop();
            }),
            Box::new(move |p| {
                let first = secrets(p)[0].clone();
                secrets(p)[4] = first;
            }),
            Box::new(move |p| {
                let first = secrets(p)[0].clone();
                secrets(p).push(first);
            }),
            Box::new(move |p| secrets(p)[0]["mode"] = json!("0444")),
            Box::new(move |p| {
                secrets(p)[0].as_object_mut().unwrap().remove("path");
            }),
            Box::new(move |p| secrets(p)[0]["SecretRef"] = json!("archive-target-g3")),
            // Writer share or environment storage in place of either volume.
            Box::new(|p| {
                reader_template(p)["volumes"][1] = json!({"name": "vlite-data", "storageType": "AzureFile", "storageName": "vlite-data"});
            }),
            Box::new(|p| reader_template(p)["volumes"][1]["storageName"] = json!("vlite-data")),
            Box::new(|p| reader_template(p)["volumes"][0]["storageType"] = json!("EmptyDir")),
            Box::new(|p| reader_template(p)["volumes"][0]["storageName"] = json!("vlite-data")),
            Box::new(|p| reader_template(p)["volumes"][1]["name"] = json!("vlite-cache")),
            // Extra, missing or reordered volumes.
            Box::new(|p| {
                reader_template(p)["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "scratch", "storageType": "EmptyDir"}));
            }),
            Box::new(|p| {
                reader_template(p)["volumes"].as_array_mut().unwrap().pop();
            }),
            Box::new(|p| {
                reader_template(p)["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .remove(0);
            }),
            Box::new(|p| {
                reader_template(p)["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .swap(0, 1);
            }),
            // Wrong, overlapping, extra, missing or sub-path mounts.
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"][1]["mountPath"] =
                    json!("/run/vlite/data");
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"][1]["mountPath"] =
                    json!("/run/vlite");
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"][0]["mountPath"] =
                    json!("/etc/vlite");
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"][0]["volumeName"] =
                    json!("vlite-data");
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"][1]["subPath"] =
                    json!("reader-a");
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"volumeName": "vlite-data", "mountPath": "/scratch"}));
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]["volumeMounts"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }),
            Box::new(|p| {
                reader_template(p)["containers"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("volumeMounts");
            }),
            Box::new(|p| {
                reader_template(p)
                    .as_object_mut()
                    .unwrap()
                    .remove("volumes");
            }),
            // Declarations in another letter case or another place.
            Box::new(|p| {
                let volumes = reader_template(p)
                    .as_object_mut()
                    .unwrap()
                    .remove("volumes");
                reader_template(p)["Volumes"] = volumes.unwrap();
            }),
            Box::new(|p| reader_template(p)["VOLUMES"] = json!(null)),
            Box::new(|p| {
                let init = reader_template(p)["containers"][0].clone();
                reader_template(p)["initContainers"] = json!([init]);
            }),
            Box::new(|p| {
                let sidecar = reader_template(p)["containers"][0].clone();
                reader_template(p)["containers"]
                    .as_array_mut()
                    .unwrap()
                    .push(sidecar);
            }),
            Box::new(|p| {
                p["resources"][1]["body"]["properties"]["volumes"] = json!([]);
            }),
            // A verified app carrying the very same layout.
            Box::new(|p| {
                let mut verified = p["resources"][1].clone();
                verified["id"] = json!(id("containerApps/vlite-app"));
                verified["ownership"] = json!("verified");
                push(p, verified);
            }),
        ];
        for (at, change) in cases.into_iter().enumerate() {
            let mut profile = delivered_reader(3);
            change(&mut profile);
            let result = parse_reader(&profile).and_then(|p| p.reader().map(|_| ()));
            let error = result.expect_err(&format!("case {at} was accepted"));
            // Anything left unexplained by the layout is either refused as
            // a delivery or, once outside it, as secret material.
            assert!(
                error.message == MOUNTS
                    || error.message == "writer profile bodies must not carry secret material",
                "case {at}: {}",
                error.message
            );
        }
        // Configured secret values are never accepted, even with the layout.
        let mut values = delivered_reader(3);
        values["resources"][1]["body"]["properties"]["configuration"]["secrets"] =
            json!([{"name": "verify-g3", "value": "fixture-only"}]);
        let error = parse_reader(&values).err().unwrap();
        assert!(!error.message.contains("fixture-only"));
        assert_eq!(
            error.message,
            "writer profile bodies must not carry secret material"
        );
        // The plain storage refusals still hold.
        undelivered(&{
            let mut p = reader_example();
            reader_template(&mut p)["volumes"] =
                json!([{"name": "scratch", "storageType": "EmptyDir"}]);
            p
        });
    }

    #[test]
    fn a_reader_profile_owns_exactly_one_app() {
        let mut two = reader_example();
        let mut second = two["resources"][1].clone();
        second["id"] = json!(id("containerApps/tenant-a-reader-2"));
        push(&mut two, second);
        reader_refused(&two, ONE_APP);
        let mut none = reader_example();
        none["resources"][1]["ownership"] = json!("verified");
        reader_refused(&none, ONE_APP);
    }

    #[test]
    fn the_example_resolves_to_its_resources_digests_bodies_and_peak() {
        let profile = Profile::resolve(&loaded(EXAMPLE.as_bytes())).unwrap();
        let example = example();
        let entries = example["resources"].as_array().unwrap();
        let expected = [
            (
                id("managedEnvironments/vlite-env"),
                false,
                Ownership::Verified,
            ),
            (
                id("managedEnvironments/vlite-env/storages/tenant-a-data"),
                false,
                Ownership::Verified,
            ),
            (id("containerApps/tenant-a-writer"), true, Ownership::Owned),
        ];
        assert_eq!(profile.resources().len(), expected.len());
        assert_eq!(profile.bodies().len(), expected.len());
        for ((desired, entry), (resource, app, ownership)) in
            profile.resources().iter().zip(entries).zip(expected)
        {
            let body = &entry["body"];
            assert_eq!(desired.resource, resource);
            assert_eq!((desired.app, desired.ownership), (app, ownership));
            assert_eq!(desired.config_digest, digest::config_digest(body));
            assert_eq!(&profile.bodies()[&resource], body);
        }
        assert_eq!(
            profile.peak(),
            Demand {
                apps: 1,
                cores_milli: 1000,
                memory_mib: 2048
            }
        );
    }

    #[test]
    fn a_verified_singleton_app_is_accepted_and_counts_only_toward_apps() {
        // Kept exactly as given, fixed segments in another case included.
        let singleton = "/SUBSCRIPTIONS/00000000-0000-0000-0000-000000000000/resourcegroups/rg-1/providers/microsoft.app/containerApps/vlite-app";
        let profile = resolves(|p| {
            push(
                p,
                json!({
                    "id": singleton,
                    "ownership": "verified",
                    "body": {"properties": {"configuration": {"activeRevisionsMode": "Single"}}}
                }),
            );
        });
        let added = &profile.resources()[3];
        assert_eq!(
            (added.resource.as_str(), added.app, added.ownership),
            (singleton, true, Ownership::Verified)
        );
        assert_eq!(
            profile.peak(),
            Demand {
                apps: 2,
                cores_milli: 1000,
                memory_mib: 2048
            }
        );
    }

    #[test]
    fn owned_apps_count_every_container_at_max_replicas_twice() {
        let profile = resolves(|p| {
            template(p)["scale"]["maxReplicas"] = json!(3);
            template(p)["containers"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "side", "resources": {"cpu": 0.25, "memory": "0.5Gi"}}));
            template(p)["initContainers"] =
                json!([{"name": "init", "resources": {"cpu": 0.125, "memory": "1.75Gi"}}]);
            let mut second = p["resources"][2].clone();
            second["id"] = json!(id("containerApps/tenant-a-writer-2"));
            second["body"]["properties"]["template"] = json!({
                "containers": [{"name": "vlite", "resources": {"cpu": 2, "memory": "4Gi"}}],
                "scale": {"maxReplicas": 1}
            });
            push(p, second);
        });
        // (500 + 250 + 125) m and (1024 + 512 + 1792) MiB at 2 x 3 replicas,
        // then 2000 m and 4096 MiB at 2 x 1.
        assert_eq!(
            profile.peak(),
            Demand {
                apps: 2,
                cores_milli: 9250,
                memory_mib: 28160
            }
        );
        // Exact at the smallest units: 1.999 cores and 1 MiB.
        let profile = resolves(|p| {
            container(p)["resources"] = json!({"cpu": 1.999, "memory": "0.0009765625Gi"});
        });
        assert_eq!(
            profile.peak(),
            Demand {
                apps: 1,
                cores_milli: 3998,
                memory_mib: 2
            }
        );
    }

    #[test]
    fn only_the_strict_schema_is_read() {
        refused_with(Profile::parse(br#"{}"#), SCHEMA);
        refused_with(Profile::parse(b"{\"resources\":"), SCHEMA);
        refused_with(Profile::parse(&[0xff, 0xfe]), SCHEMA);
        refused(|p| p["version"] = json!(1), SCHEMA);
        refused(|p| p["resources"][0]["name"] = json!("vlite-env"), SCHEMA);
        for ownership in [
            json!("adopted"),
            json!("Owned"),
            json!("VERIFIED"),
            json!(null),
        ] {
            refused(|p| p["resources"][0]["ownership"] = ownership, SCHEMA);
        }
        for field in ["id", "ownership", "body"] {
            refused(|p| remove(&mut p["resources"][0], field), SCHEMA);
        }
        refused(|p| p["resources"][0]["id"] = json!(7), SCHEMA);
        refused(|p| p["resources"] = json!({}), SCHEMA);
        refused(|p| *p = json!(null), SCHEMA);
        refused(
            |p| p["resources"] = json!([]),
            "writer profile names no resources",
        );
    }

    #[test]
    fn ids_are_strict_and_unique_and_only_non_singleton_apps_are_owned() {
        for bad in [
            String::new(),
            id("containerApps/Tenant-A-Writer"),
            id("jobs/tenant-a-writer"),
            id("containerApps/tenant-a-writer/revisions/r1"),
            SCOPE.replace("Microsoft.App", "Microsoft.Storage") + "/storageAccounts/acct",
        ] {
            refused(
                |p| p["resources"][2]["id"] = json!(bad),
                "writer profile names an unsupported resource ID",
            );
        }
        refused(
            |p| p["resources"][2]["id"] = json!(id("containerApps/vlite-app")),
            "the operation never owns a live singleton resource",
        );
        const TWICE: &str = "writer profile names a resource twice";
        refused(
            |p| {
                let env = p["resources"][0].clone();
                push(p, env);
            },
            TWICE,
        );
        refused(
            |p| {
                let mut env = p["resources"][0].clone();
                env["id"] = json!(id("MANAGEDENVIRONMENTS/VLITE-ENV"));
                push(p, env);
            },
            TWICE,
        );
        const APPS: &str = "the operation may own only container apps";
        refused(|p| p["resources"][0]["ownership"] = json!("owned"), APPS);
        refused(|p| p["resources"][1]["ownership"] = json!("owned"), APPS);
        refused(
            |p| p["resources"][2]["id"] = json!(id("containerApps/vlite-app")),
            "the operation never owns a live singleton resource",
        );
    }

    #[test]
    fn bodies_are_objects_without_secret_material_or_the_owner_tag() {
        for body in [json!(null), json!([]), json!("{}"), json!(1)] {
            refused(
                |p| p["resources"][0]["body"] = body,
                "every writer profile body must be a JSON object",
            );
        }
        const SECRET: &str = "writer profile bodies must not carry secret material";
        refused(
            |p| writer(p)["properties"]["configuration"]["secrets"] = json!([]),
            SECRET,
        );
        refused(
            |p| p["resources"][1]["body"]["properties"]["azureFile"]["accountKey"] = json!("k"),
            SECRET,
        );
        refused(
            |p| container(p)["env"] = json!([{"name": "a", "AccountKey": "k"}]),
            SECRET,
        );
        refused(
            |p| p["resources"][0]["body"]["x"] = json!([[{"y": {"PASSWORD": "p"}}]]),
            SECRET,
        );
        refused(|p| writer(p)["Secrets"] = json!(null), SECRET);
        for key in [
            "clientSecret",
            "connectionString",
            "certificatePassword",
            "sasToken",
            "sharedKey",
            "PRIVATEKEY",
        ] {
            refused(|p| writer(p)[key] = json!("v"), SECRET);
            refused(
                |p| container(p)["env"] = json!([{"name": "a", "x": [{ key: "v" }]}]),
                SECRET,
            );
        }
        const TAGS: &str = "writer profile tags must be an object without the owner tag";
        for key in ["vlite-tenant", "VLite-Tenant", "VLITE-TENANT"] {
            refused(
                |p| p["resources"][0]["body"]["tags"] = json!({ key: "x" }),
                TAGS,
            );
        }
        for tags in [json!(null), json!([]), json!("vlite-tenant")] {
            refused(|p| writer(p)["tags"] = tags, TAGS);
        }
        refused(|p| writer(p)["Tags"] = json!({"vlite-tenant": "x"}), CASE);
        // A secret reference and other tags are not refused.
        let profile = resolves(|p| {
            writer(p)["tags"] = json!({"team": "a", "owner": "vlite-tenant"});
            writer(p)["properties"]["configuration"]["registries"] =
                json!([{"server": "example.azurecr.io", "passwordSecretRef": "registry"}]);
            container(p)["env"] = json!([{"name": "a", "secretRef": "registry"}]);
        });
        assert_eq!(profile.resources().len(), 3);
    }

    #[test]
    fn env_values_are_accepted_only_for_listed_non_secret_names() {
        const SECRET: &str = "writer profile bodies must not carry secret material";
        for name in [
            "VLITE_SERVE_MODE",
            "VLITE_TRUSTED_PROXY",
            "VLITE_ADMIN_DIR",
            "VLITE_ADMIN_USERNAME",
            "VLITE_SESSION_IDLE_MINUTES",
            "VLITE_SESSION_MAX_HOURS",
            "VLITE_AUTO_MAINTENANCE_INTERVAL_SECS",
            "VLITE_BACKUP_INTERVAL_SECS",
            "VLITE_BACKUP_RETENTION_ENABLED",
            "VLITE_BACKUP_RETAIN_LAST",
            "VLITE_BACKUP_RETAIN_DAYS",
            "VLITE_BACKUP_DRILL_EVERY",
            "VLITE_BACKUP_DRILL_MAX_BYTES",
            "VLITE_SLOW_QUERY_MS",
            "VLITE_METRICS_WITH_MEMORY",
            "RUST_LOG",
        ] {
            resolves(|p| container(p)["env"] = json!([{"name": name, "value": "setting"}]));
        }
        for name in [
            "VLITE_AUTH_TOKEN",
            "VLITE_READ_ONLY_TOKEN",
            "VLITE_ENCRYPTION_KEY",
            "VLITE_ENCRYPTION_KEY_HEX",
            "VLITE_EMBEDDING_KEY",
            "VLITE_EMBEDDING_URL",
            "vlite_serve_mode",
            "rust_log",
            "UNKNOWN",
        ] {
            for key in ["env", "Env", "ENV"] {
                refused(
                    |p| container(p)[key] = json!([{"name": name, "value": "material"}]),
                    SECRET,
                );
                resolves(|p| container(p)[key] = json!([{"name": name, "secretRef": "reference"}]));
            }
        }
        resolves(|p| container(p)["env"] = json!([]));
        refused(
            |p| {
                writer(p)["properties"]["template"]["initContainers"] = json!([{
                    "name": "init",
                    "resources": {"cpu": 0.5, "memory": "1Gi"},
                    "env": [{"name": "VLITE_AUTH_TOKEN", "value": "material"}]
                }]);
            },
            SECRET,
        );
        refused(
            |p| {
                p["resources"][0]["body"]["nested"] =
                    json!([[{"ENV": [{"name": "UNKNOWN", "value": "material"}]}]]);
            },
            SECRET,
        );
    }

    #[test]
    fn env_entries_carry_only_a_name_and_one_source() {
        const SECRET: &str = "writer profile bodies must not carry secret material";
        for env in [
            json!(null),
            json!({}),
            json!("value"),
            json!(true),
            json!(1),
        ] {
            for key in ["env", "Env", "ENV"] {
                refused(|p| container(p)[key] = env.clone(), SECRET);
            }
        }
        for entry in [
            json!(null),
            json!([]),
            json!("entry"),
            json!(1),
            json!(true),
            json!({"value": "setting"}),
            json!({"secretRef": "reference"}),
            json!({"name": "", "value": "setting"}),
            json!({"name": "", "secretRef": "reference"}),
            json!({"name": null, "secretRef": "reference"}),
            json!({"name": 1, "value": "setting"}),
            json!({"name": "VLITE_SERVE_MODE"}),
            json!({"name": "VLITE_SERVE_MODE", "value": "setting", "secretRef": "reference"}),
            json!({"name": "VLITE_SERVE_MODE", "value": "setting", "extra": "data"}),
            json!({"name": "a", "secretRef": "reference", "extra": "data"}),
            json!({"name": "VLITE_SERVE_MODE", "Value": "setting"}),
            json!({"name": "VLITE_SERVE_MODE", "value": "setting", "Value": "material"}),
            json!({"Name": "VLITE_SERVE_MODE", "value": "setting"}),
            json!({"name": "a", "SecretRef": "reference"}),
        ] {
            refused(|p| container(p)["env"] = json!([entry]), SECRET);
        }
        for source in ["value", "secretRef"] {
            for value in [
                json!(null),
                json!(1),
                json!(true),
                json!([]),
                json!({"secretRef": "reference"}),
            ] {
                refused(
                    |p| {
                        container(p)["env"] = json!([{"name": "VLITE_SERVE_MODE", source: value}]);
                    },
                    SECRET,
                );
            }
            resolves(|p| {
                container(p)["env"] = json!([{"name": "VLITE_SERVE_MODE", source: ""}]);
            });
        }
    }

    #[test]
    fn command_and_args_reject_inline_secrets_but_allow_secret_file_paths() {
        const SECRET: &str = "writer profile bodies must not carry secret material";
        for key in ["args", "command"] {
            for value in [
                json!(["--password", "plaintext"]),
                json!(["--access-token=plaintext"]),
                json!(["--connection-string", "AccountKey=plaintext"]),
                json!(["Bearer: plaintext"]),
                json!(["--header", "Authorization: Bearer", "plaintext"]),
                json!(["vlk_plaintext"]),
                json!(["--endpoint=https://example.invalid/archive?sv=1&sig=fixture"]),
                json!(["-----BEGIN PRIVATE KEY-----"]),
                json!({"value": "not an argument vector"}),
                json!(["--token-file", null]),
            ] {
                refused(|p| container(p)[key] = value.clone(), SECRET);
            }
        }

        let profile = resolves(|p| {
            container(p)["command"] = json!(["/usr/local/bin/vlite-server"]);
            container(p)["args"] = json!([
                "/data/vectors.vlite",
                "--gateway-trust-file",
                "/run/vlite/trust.json",
                "--token-file",
                "/run/secrets/admin-token",
                "--encryption-key-file=/run/secrets/database-key",
                "--authority-target-file=/run/vlite/authority.json"
            ]);
        });
        assert_eq!(profile.resources().len(), 3);
    }

    #[test]
    fn every_app_runs_a_single_revision() {
        for mode in [
            json!("Multiple"),
            json!("single"),
            json!("SINGLE"),
            json!(null),
            json!(true),
        ] {
            refused(
                |p| writer(p)["properties"]["configuration"]["activeRevisionsMode"] = mode,
                SINGLE,
            );
        }
        refused(
            |p| {
                remove(
                    &mut writer(p)["properties"]["configuration"],
                    "activeRevisionsMode",
                )
            },
            SINGLE,
        );
        refused(
            |p| writer(p)["properties"]["configuration"] = json!("Single"),
            SINGLE,
        );
        // A verified app is held to it too.
        refused(
            |p| {
                push(
                    p,
                    json!({
                        "id": id("containerApps/vlite-app"),
                        "ownership": "verified",
                        "body": {"location": "westus2"}
                    }),
                );
            },
            SINGLE,
        );
        // A key the schema reads is spelled exactly, alone or beside another
        // case of it: ARM may read that one in its place.
        refused(
            |p| {
                let properties = writer(p)
                    .as_object_mut()
                    .unwrap()
                    .remove("properties")
                    .unwrap();
                writer(p)["Properties"] = properties;
            },
            CASE,
        );
        refused(
            |p| {
                writer(p)["properties"]["Configuration"] =
                    json!({"activeRevisionsMode": "Multiple"})
            },
            CASE,
        );
        refused(
            |p| writer(p)["properties"]["configuration"]["activeRevisionsmode"] = json!("Multiple"),
            CASE,
        );
    }

    #[test]
    fn an_owned_app_states_its_replicas_and_every_container_resource() {
        refused(
            |p| remove(&mut template(p)["scale"], "maxReplicas"),
            REPLICAS,
        );
        refused(|p| remove(template(p), "scale"), REPLICAS);
        for replicas in [
            json!(0),
            json!(-1),
            json!(1.5),
            json!(1.0),
            json!("1"),
            json!(null),
        ] {
            refused(|p| template(p)["scale"]["maxReplicas"] = replicas, REPLICAS);
        }
        refused(|p| template(p)["scale"]["MaxReplicas"] = json!(1000), CASE);
        refused(|p| template(p)["containers"] = json!([]), CONTAINERS);
        refused(|p| template(p)["containers"] = json!({}), CONTAINERS);
        refused(|p| remove(template(p), "containers"), CONTAINERS);
        refused(
            |p| template(p)["initContainers"] = json!({}),
            "initContainers must be a list",
        );
        for cpu in [
            json!(0),
            json!(0.0),
            json!(0.1234),
            json!("0.5"),
            json!(-0.5),
            json!(1e-7),
            json!(1e300),
            json!(null),
        ] {
            refused(|p| container(p)["resources"]["cpu"] = cpu, CPU);
        }
        refused(|p| remove(&mut container(p)["resources"], "cpu"), CPU);
        refused(|p| remove(container(p), "resources"), CPU);
        refused(|p| container(p)["resources"]["CPU"] = json!(4), CASE);
        for memory in [
            json!("0.1Gi"),
            json!("1G"),
            json!("1gi"),
            json!("1024Mi"),
            json!("0Gi"),
            json!("1.Gi"),
            json!(".5Gi"),
            json!("+1Gi"),
            json!(" 1Gi"),
            json!(1),
        ] {
            refused(|p| container(p)["resources"]["memory"] = memory, MEMORY);
        }
        refused(|p| remove(&mut container(p)["resources"], "memory"), MEMORY);
        // Init containers are held to the same rules, in any letter case.
        refused(
            |p| {
                template(p)["initContainers"] = json!([{"name": "init", "resources": {"cpu": 0.5}}])
            },
            MEMORY,
        );
        refused(
            |p| {
                template(p)["InitContainers"] =
                    json!([{"name": "init", "resources": {"cpu": 4, "memory": "8Gi"}}])
            },
            CASE,
        );
    }

    #[test]
    fn peak_demand_arithmetic_is_checked() {
        refused(
            |p| template(p)["scale"]["maxReplicas"] = json!(u64::MAX),
            RANGE,
        );
        refused(
            |p| template(p)["scale"]["maxReplicas"] = json!(1u64 << 62),
            RANGE,
        );
        // Two containers that each fit but not together.
        refused(
            |p| {
                container(p)["resources"]["memory"] = json!("16000000000000000Gi");
                let again = container(p).clone();
                template(p)["containers"]
                    .as_array_mut()
                    .unwrap()
                    .push(again);
            },
            RANGE,
        );
        // Two apps that each fit but not together.
        refused(
            |p| {
                template(p)["scale"]["maxReplicas"] = json!(1u64 << 52);
                container(p)["resources"]["cpu"] = json!(1);
                let mut second = p["resources"][2].clone();
                second["id"] = json!(id("containerApps/tenant-a-writer-2"));
                push(p, second);
            },
            RANGE,
        );
        // One value beyond the range is itself invalid.
        refused(
            |p| container(p)["resources"]["memory"] = json!("18014398509481984Gi"),
            MEMORY,
        );
        refused(|p| container(p)["resources"]["cpu"] = json!(u64::MAX), CPU);
    }

    #[test]
    fn missing_writer_profile_content_is_unavailable() {
        let mut l = loaded(EXAMPLE.as_bytes());
        l.contents.remove(&sha(EXAMPLE.as_bytes())).unwrap();
        let error = Profile::resolve(&l).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "operation_input_unavailable"
            )
        );
    }

    #[test]
    fn no_other_operation_kind_has_a_profile_schema() {
        let mut l = loaded(EXAMPLE.as_bytes());
        // Even a schema-valid retained profile is not read for them.
        let content = sha(EXAMPLE.as_bytes());
        for payload in [
            Payload::SetReaders {
                tenant_id: T.into(),
                fleet: Fleet::Absent {},
            },
            Payload::Retire {
                tenant_id: T.into(),
                expected_receipt: "receipt".into(),
                reason: "done".into(),
                data_disposition: DataDisposition::Retain,
            },
            Payload::Migrate {
                tenant_id: T.into(),
                expected_source_route: "route".into(),
                expected_source_lineage: 1,
                target_profile: content.clone(),
                resources: vec![APP.into()],
                migration_profile: content.clone(),
                verification_policy: content.clone(),
                onboarding_policy: content,
            },
        ] {
            l.intent.payload = payload;
            let error = Profile::resolve(&l).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, "profile_unsupported")
            );
        }
    }

    #[test]
    fn a_resolved_profile_still_needs_every_production_proof() {
        let profile = || Profile::resolve(&loaded(EXAMPLE.as_bytes())).unwrap();
        let code = |r: Result<Preflighted, ApiError>| r.err().unwrap().code;
        // Production holds no qualification, quota or budget proof.
        assert_eq!(
            code(aca::preflight(profile(), None, None, None)),
            "qualification_missing"
        );
        let (q, b) = (Qualification::for_test(), BudgetApproval::for_test());
        let peak = profile().peak();
        let room = QuotaProof::for_test(peak);
        assert!(aca::preflight(profile(), Some(&q), Some(&room), Some(&b)).is_ok());
        for short in [
            Demand { apps: 0, ..peak },
            Demand {
                cores_milli: peak.cores_milli - 1,
                ..peak
            },
            Demand {
                memory_mib: peak.memory_mib - 1,
                ..peak
            },
        ] {
            let short = QuotaProof::for_test(short);
            assert_eq!(
                code(aca::preflight(profile(), Some(&q), Some(&short), Some(&b))),
                "quota_exceeded"
            );
        }
    }
}

/// DD-009 slice E0, review A3: a journal with no suffix keeps its exact
/// pre-E0 bytes, field order included, not only its keys. The real writer's
/// claimed journal, without a step and with one, is byte for byte its pre-E0
/// golden. A journal from before the fence (no attempt, fence 0) and a
/// closed one decode and re-encode to their exact bytes. A frozen copy of
/// the pre-E0 struct reads each golden, and refuses a journal with a suffix.
#[test]
fn dd009_e0_review_a3_a_journal_without_a_suffix_keeps_its_exact_bytes() {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PreE0 {
        schema: String,
        operation_id: String,
        generation: u64,
        #[serde(default)]
        attempt: Option<String>,
        #[serde(default)]
        fence: u64,
        steps: Vec<Value>,
        closed: bool,
    }
    let w = world();
    let id = accepted_id(&w);
    let name = format!("{PREFIX}/operations/{id}/journal.json");
    let head = format!(r#"{{"schema":"vlite.tenant-operation/1","operation_id":"{id}","#);
    let owner = w.ops.claim(&id, "worker-a", None).unwrap();
    let claimed = format!(
        r#"{head}"generation":1,"attempt":"worker-a","fence":1,"steps":[],"closed":false}}"#
    );
    assert_eq!(w.memory.raw(&name).unwrap(), claimed.as_bytes());
    w.ops
        .record_fenced(&id, &owner, &action("create_app", false))
        .unwrap();
    let step = concat!(
        r#"{"sequence":1,"attempt":"worker-a","action":{"resource":"#,
        r#""/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer","#,
        r#""operation":"create_app","#,
        r#""request_digest":"89e835f3c782a2946a703107aa890a9b89650eb891fe8ce29da46094b71e6ed7","#,
        r#""destructive":false},"outcome":{"state":"uncertain"}}"#
    );
    let stepped = format!(
        r#"{head}"generation":2,"attempt":"worker-a","fence":1,"steps":[{step}],"closed":false}}"#
    );
    assert_eq!(w.memory.raw(&name).unwrap(), stepped.as_bytes());
    let unfenced = format!(r#"{head}"generation":3,"steps":[],"closed":false}}"#);
    let closed = format!(
        r#"{head}"generation":4,"attempt":"worker-a","fence":2,"steps":[{step}],"closed":true}}"#
    );
    for golden in [&claimed, &stepped, &unfenced, &closed] {
        let journal: Journal = serde_json::from_slice(golden.as_bytes()).unwrap();
        assert!(journal.suffix.is_none());
        assert_eq!(
            serde_json::to_vec(&journal).unwrap(),
            golden.as_bytes(),
            "{golden}"
        );
        let legacy: PreE0 = serde_json::from_slice(golden.as_bytes()).unwrap();
        assert_eq!(
            (
                legacy.schema,
                legacy.operation_id,
                legacy.generation,
                legacy.attempt,
                legacy.fence,
                legacy.steps.len(),
                legacy.closed
            ),
            (
                journal.schema,
                journal.operation_id,
                journal.generation,
                journal.attempt,
                journal.fence,
                journal.steps.len(),
                journal.closed
            ),
            "{golden}"
        );
    }
    // A binary from before E0 refuses a journal with a suffix: it fails
    // closed.
    let mut suffixed: Value = serde_json::from_str(&stepped).unwrap();
    suffixed["suffix"] = json!({
        "schema": "vlite.tenant-deployment.transfer-suffix.v1",
        "phase_two_id": "phase-two",
        "lifecycle_generation": 1,
        "transfer_receipt": "a".repeat(64),
    });
    let suffixed = serde_json::to_vec(&suffixed).unwrap();
    assert!(
        serde_json::from_slice::<Journal>(&suffixed)
            .unwrap()
            .suffix
            .is_some()
    );
    assert!(serde_json::from_slice::<PreE0>(&suffixed).is_err());
}

/// DD-009 E7 item 9, ruling 1: the R1 hook's killing test at `update_journal_at`.
#[path = "journal_r1_hook_tests.rs"]
mod journal_r1_hook;
