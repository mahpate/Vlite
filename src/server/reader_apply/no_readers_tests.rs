use super::*;
use crate::server::{
    cloud_backup::{Blob, ObjectPage},
    control_state::{ReadRouting, Route},
    failover::operations::phase_two::lifecycle::suffix::contract::SuffixIdentity,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Write,
    path::Path,
    sync::Mutex,
};

const TENANT: &str = "11111111111111111111111111111111";

#[derive(Default)]
struct FakeStore {
    pages: Mutex<VecDeque<ObjectPage>>,
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    calls: Mutex<Vec<Option<String>>>,
    corrupt_readback: bool,
}

impl FakeStore {
    fn pages(pages: Vec<(Vec<&str>, Option<&str>)>) -> Self {
        Self {
            pages: Mutex::new(
                pages
                    .into_iter()
                    .map(|(names, marker)| ObjectPage {
                        names: names.into_iter().map(str::to_owned).collect(),
                        next_marker: marker.map(str::to_owned),
                    })
                    .collect(),
            ),
            ..Self::default()
        }
    }

    fn insert(&self, name: &str, bytes: &[u8]) {
        self.objects
            .lock()
            .unwrap()
            .insert(name.into(), bytes.into());
    }
}

impl ObjectStore for FakeStore {
    fn list_page(
        &self,
        prefix: &str,
        marker: Option<&str>,
        _: usize,
    ) -> std::result::Result<ObjectPage, StoreError> {
        self.calls.lock().unwrap().push(marker.map(str::to_owned));
        if let Some(page) = self.pages.lock().unwrap().pop_front() {
            return Ok(page);
        }
        Ok(ObjectPage {
            names: self
                .objects
                .lock()
                .unwrap()
                .keys()
                .filter(|name| name.starts_with(prefix))
                .cloned()
                .collect(),
            next_marker: None,
        })
    }

    fn get(&self, name: &str, max: u64) -> std::result::Result<Blob, StoreError> {
        let bytes = self
            .objects
            .lock()
            .unwrap()
            .get(name)
            .cloned()
            .ok_or(StoreError::NotFound)?;
        if bytes.len() as u64 > max {
            return Err(StoreError::TooLarge);
        }
        Ok(Blob {
            bytes: if self.corrupt_readback {
                b"different".to_vec()
            } else {
                bytes
            },
            etag: "actual-etag".into(),
        })
    }

    fn put(
        &self,
        name: &str,
        bytes: &[u8],
        cond: Cond<'_>,
    ) -> std::result::Result<String, StoreError> {
        assert!(matches!(cond, Cond::Create));
        let mut objects = self.objects.lock().unwrap();
        if objects.contains_key(name) {
            return Err(StoreError::Conflict);
        }
        objects.insert(name.into(), bytes.into());
        Ok("actual-etag".into())
    }

    fn list(&self, _: &str) -> std::result::Result<Vec<String>, StoreError> {
        panic!("must use list_page")
    }
    fn download(&self, _: &str, _: &mut dyn Write, _: u64) -> std::result::Result<u64, StoreError> {
        panic!("no payload downloads")
    }
    fn put_file(&self, _: &str, _: &Path, _: Cond<'_>) -> std::result::Result<String, StoreError> {
        panic!("no file writes")
    }
    fn delete(&self, _: &str) -> std::result::Result<(), StoreError> {
        panic!("no deletions")
    }
}

fn scope(prefix: &str) -> Scope {
    Scope {
        store_id: "trusted-account-and-endpoint".into(),
        container: "coordination".into(),
        prefix: prefix.into(),
    }
}

fn limits() -> Limits {
    Limits {
        page_size: 100,
        pages: 10,
        objects: 100,
        bytes: 100_000,
        object_bytes: 4096,
        manifest_bytes: 100_000,
    }
}

fn reference(name: &str) -> Reference {
    Reference {
        name: name.into(),
        digest: digest(name.as_bytes()),
        etag: "source-etag".into(),
    }
}

fn custody() -> Custody {
    Custody {
        identity: SuffixIdentity {
            tenant: TENANT.into(),
            operation_id: "22222222222222222222222222222222".into(),
            phase_two_id: "phase-two".into(),
            request_digest: digest(b"request"),
            target_digest: digest(b"target"),
            authority_store_id: scope("a/").store_id,
            authority_prefix: "a/".into(),
            lifecycle_generation: 1,
            attempt: "owner".into(),
            fence: 1,
            reservation_id: "reservation".into(),
            reservation_generation: 1,
            transfer_receipt: digest(b"transfer"),
            context_digest: digest(b"context"),
            measurement_profile: "qualified".into(),
        },
        transfer: true,
        cancellation_requested: false,
        slot: reference("slot"),
        owner: Some(Owner {
            attempt: "owner".into(),
            fence: 1,
        }),
    }
}

fn history() -> RouteHistory {
    RouteHistory {
        tenant: TENANT.into(),
        expected_route_at_reservation: None,
        record_at_reservation: None,
        permanent_writer_profile: true,
        reservation: reference("bootstrap-reservation"),
        current: None,
        links: Vec::new(),
        observation: reference("control-state"),
    }
}

struct FakeSources {
    live: Mutex<VecDeque<Custody>>,
    history: RouteHistory,
}

impl Default for FakeSources {
    fn default() -> Self {
        Self {
            live: Mutex::new(VecDeque::from([custody(), custody()])),
            history: history(),
        }
    }
}

impl Sources for FakeSources {
    fn custody(&self) -> Result<Custody> {
        Ok(self.live.lock().unwrap().pop_front().expect("live reload"))
    }

    fn route_history(&self) -> Result<RouteHistory> {
        Ok(self.history.clone())
    }

    fn operation_object(&self, name: &str, bytes: &[u8]) -> Result<OperationObject> {
        // Fixture decoder only. Production must delegate to Operations.
        match bytes {
            b"create" => Ok(OperationObject {
                tenant: TENANT.into(),
                create: true,
                intent: reference(name),
            }),
            b"other" => Ok(OperationObject {
                tenant: "33333333333333333333333333333333".into(),
                create: true,
                intent: reference(name),
            }),
            _ => Err(refused(Code::InvalidHistory, "corrupt operation")),
        }
    }
}

fn collect_with(
    coord: &FakeStore,
    operations: &FakeStore,
    sources: &impl Sources,
) -> Result<InventoryEvidence> {
    reload(
        &Domain {
            coordination: coord,
            operations,
            authority: scope("a/"),
            operation_root: scope("o"),
        },
        sources,
        &custody(),
        limits(),
    )
}

fn assert_code<T: std::fmt::Debug>(result: Result<T>, code: Code) {
    assert!(matches!(result, Err(Outcome::Refused { code: actual, .. }) if actual == code));
}

fn assert_changed<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(
        result,
        Err(Outcome::Pending {
            category: Category::Changed,
            ..
        })
    ));
}

#[test]
fn empty_intermediate_page_follows_marker_and_finds_pin() {
    let store = FakeStore::pages(vec![
        (vec![], Some("opaque")),
        (vec!["a/reader-pins/malformed"], None),
    ]);
    assert_code(
        empty_scan(&store, scope("a/reader-pins/"), limits(), Code::RawPins),
        Code::RawPins,
    );
    assert_eq!(
        *store.calls.lock().unwrap(),
        vec![None, Some("opaque".into())]
    );
}

#[test]
fn empty_intermediate_page_requires_explicit_terminal_and_hashes_markers() {
    let first = FakeStore::pages(vec![(vec![], Some("opaque")), (vec![], None)]);
    let scan = strict_scan(&first, scope("p/"), limits()).unwrap();
    assert_eq!(scan.pages, 2);
    assert!(scan.terminal);
    assert_ne!(
        scan.transcript_digest,
        strict_scan(&FakeStore::default(), scope("p/"), limits())
            .unwrap()
            .transcript_digest
    );
}

#[test]
fn repeated_marker_refuses() {
    let store = FakeStore::pages(vec![(vec![], Some("x")), (vec![], Some("x"))]);
    assert_code(strict_scan(&store, scope("p/"), limits()), Code::Listing);
}

#[test]
fn out_of_order_and_duplicate_names_refuse_across_pages() {
    for (first, second) in [("p/b", "p/a"), ("p/a", "p/a")] {
        let store = FakeStore::pages(vec![(vec![first], Some("x")), (vec![second], None)]);
        assert_code(strict_scan(&store, scope("p/"), limits()), Code::Listing);
    }
}

#[test]
fn out_of_prefix_name_refuses() {
    let store = FakeStore::pages(vec![(vec!["foreign/a"], None)]);
    assert_code(strict_scan(&store, scope("p/"), limits()), Code::Listing);
}

#[test]
fn page_object_and_byte_budgets_refuse_without_truncation() {
    let mut budget = limits();
    budget.pages = 1;
    assert_code(
        strict_scan(
            &FakeStore::pages(vec![(vec![], Some("x")), (vec![], None)]),
            scope("p/"),
            budget,
        ),
        Code::Capacity,
    );
    budget = limits();
    budget.objects = 1;
    assert_code(
        strict_scan(
            &FakeStore::pages(vec![(vec!["p/a", "p/b"], None)]),
            scope("p/"),
            budget,
        ),
        Code::Capacity,
    );
    budget = limits();
    budget.bytes = 2;
    assert_code(
        strict_scan(
            &FakeStore::pages(vec![(vec!["p/long"], None)]),
            scope("p/"),
            budget,
        ),
        Code::Capacity,
    );
}

#[test]
fn malformed_pin_name_blocks_without_decoding_or_get() {
    let coord = FakeStore::default();
    coord.insert("a/reader-pins/not-a-pin", b"malformed");
    assert_code(
        collect_with(&coord, &FakeStore::default(), &FakeSources::default()),
        Code::RawPins,
    );
}

#[test]
fn unreadable_listed_operation_is_pending_not_empty() {
    let operations = FakeStore::pages(vec![
        (vec![], None),
        (vec![], None),
        (vec!["o/operations/unreadable"], None),
    ]);
    assert!(matches!(
        collect_with(&FakeStore::default(), &operations, &FakeSources::default()),
        Err(Outcome::Pending {
            category: Category::Changed,
            ..
        })
    ));
}

#[test]
fn any_binding_generation_blocks() {
    let operations = FakeStore::default();
    operations.insert(&format!("o/archive-targets/{TENANT}/g99.json"), b"binding");
    assert_code(
        collect_with(&FakeStore::default(), &operations, &FakeSources::default()),
        Code::Binding,
    );
}

#[test]
fn any_materialization_blocks() {
    let operations = FakeStore::default();
    operations.insert(
        &format!("o/reader-materializations/{TENANT}/old-app/g99/enrollment.json"),
        b"history",
    );
    assert_code(
        collect_with(&FakeStore::default(), &operations, &FakeSources::default()),
        Code::Materializations,
    );
}

#[test]
fn retained_create_for_tenant_refuses() {
    let operations = FakeStore::default();
    operations.insert("o/operations/op/intent.json", b"create");
    assert_code(
        collect_with(&FakeStore::default(), &operations, &FakeSources::default()),
        Code::CreateIntent,
    );
}

#[test]
fn corrupt_operation_record_refuses_even_if_tenant_unknown() {
    let operations = FakeStore::default();
    operations.insert("o/operations/op/journal.json", b"corrupt");
    assert_code(
        collect_with(&FakeStore::default(), &operations, &FakeSources::default()),
        Code::InvalidHistory,
    );
}

#[test]
fn route_present_at_reservation_refuses() {
    for expected in [false, true] {
        let mut h = history();
        if expected {
            h.expected_route_at_reservation = Some(digest(b"old"));
        } else {
            h.record_at_reservation = Some(digest(b"old"));
        }
        assert_code(prove_routes(h), Code::RouteGenesis);
    }
}

fn writer_link() -> RouteLink {
    let mut route = Route::dedicated_for_test(TENANT, 1);
    route.reader = None;
    RouteLink {
        previous: None,
        route,
        generation: 2,
        operation: "transfer".into(),
        request_digest: digest(b"request"),
        receipt: reference("route-receipt"),
        slot_receipt: Receipt {
            operation_id: "transfer".into(),
            request_digest: digest(b"request"),
            generation: 2,
            route_digest: String::new(),
            lineage: 0x1234,
            epoch: 1,
            proof_digest: digest(b"proof"),
        },
    }
}

#[test]
fn reader_route_in_chain_refuses() {
    let mut h = history();
    let mut link = writer_link();
    link.route.read_routing = ReadRouting::Readers;
    link.route.reader = Some("https://reader.internal".into());
    link.slot_receipt.route_digest = route_digest(&link.route);
    h.current = Some(link.slot_receipt.route_digest.clone());
    h.links.push(link);
    assert_code(prove_routes(h), Code::RouteChain);
}

#[test]
fn current_writer_route_without_chain_refuses() {
    let mut h = history();
    h.current = Some(route_digest(&writer_link().route));
    assert_code(prove_routes(h), Code::RouteChain);
}

#[test]
fn authenticated_writer_route_chain_succeeds_and_broken_link_refuses() {
    let mut h = history();
    let mut link = writer_link();
    link.slot_receipt.route_digest = route_digest(&link.route);
    h.current = Some(link.slot_receipt.route_digest.clone());
    h.links.push(link);
    assert!(prove_routes(h.clone()).is_ok());
    h.links[0].previous = Some(digest(b"unknown"));
    assert_code(prove_routes(h), Code::RouteChain);
}

#[test]
fn slot_changed_between_live_reloads_is_pending() {
    let sources = FakeSources::default();
    sources.live.lock().unwrap()[1].identity.target_digest = digest(b"changed");
    assert_changed(collect_with(
        &FakeStore::default(),
        &FakeStore::default(),
        &sources,
    ));
    assert!(sources.live.lock().unwrap().is_empty());
}

#[test]
fn owner_fence_changed_between_reloads_is_pending() {
    let sources = FakeSources::default();
    sources.live.lock().unwrap()[1]
        .owner
        .as_mut()
        .unwrap()
        .fence += 1;
    assert_changed(collect_with(
        &FakeStore::default(),
        &FakeStore::default(),
        &sources,
    ));
}

#[test]
fn different_held_owner_refuses() {
    let sources = FakeSources::default();
    sources.live.lock().unwrap()[0]
        .owner
        .as_mut()
        .unwrap()
        .attempt = "other".into();
    assert_code(
        collect_with(&FakeStore::default(), &FakeStore::default(), &sources),
        Code::Owner,
    );
}

#[test]
fn missing_accessors_are_typed_unsupported() {
    struct Missing;
    impl Sources for Missing {}
    assert!(matches!(
        Missing.custody(),
        Err(Outcome::Unsupported { .. })
    ));
    assert!(matches!(
        Missing.route_history(),
        Err(Outcome::Unsupported { .. })
    ));
    assert!(matches!(
        Missing.operation_object("name", b"bytes"),
        Err(Outcome::Unsupported { .. })
    ));
}

#[test]
fn cancelled_transfer_and_missing_owner_are_pending() {
    for cancelled in [false, true] {
        let sources = FakeSources::default();
        if cancelled {
            sources.live.lock().unwrap()[0].cancellation_requested = true;
        } else {
            sources.live.lock().unwrap()[0].owner = None;
        }
        assert_changed(collect_with(
            &FakeStore::default(),
            &FakeStore::default(),
            &sources,
        ));
    }
}

#[test]
fn missing_managed_mark_and_mismatched_receipt_refuse() {
    let mut h = history();
    h.permanent_writer_profile = false;
    assert_code(prove_routes(h), Code::RouteGenesis);
    let mut h = history();
    let mut link = writer_link();
    link.slot_receipt.route_digest = route_digest(&link.route);
    h.current = Some(link.slot_receipt.route_digest.clone());
    link.slot_receipt.request_digest = digest(b"wrong request");
    h.links.push(link);
    assert_code(prove_routes(h), Code::RouteChain);
}

#[test]
fn operation_payload_and_manifest_byte_budgets_refuse() {
    let coord = FakeStore::default();
    let operations = FakeStore::default();
    operations.insert("o/operations/other/intent.json", b"other");
    let domain = Domain {
        coordination: &coord,
        operations: &operations,
        authority: scope("a/"),
        operation_root: scope("o"),
    };
    let mut budget = limits();
    budget.bytes = "o/operations/other/intent.json".len() as u64;
    assert_code(
        reload(&domain, &FakeSources::default(), &custody(), budget),
        Code::Capacity,
    );
    let evidence = reload(&domain, &FakeSources::default(), &custody(), limits()).unwrap();
    budget = limits();
    budget.manifest_bytes = 1;
    assert_code(persist(&coord, &evidence, budget), Code::Capacity);
    assert!(coord.objects.lock().unwrap().is_empty());
}

#[test]
fn store_errors_never_turn_into_empty_evidence() {
    assert_eq!(
        store_error(StoreError::Unknown("transport detail".into())),
        pending(Category::Unreadable, "store outcome is unknown")
    );
    assert_eq!(
        store_error(StoreError::Failed("permission detail".into())),
        refused(Code::Store, "store refused access or returned invalid data")
    );
}

#[test]
fn manifest_conflicting_bytes_refuse() {
    let coord = FakeStore::default();
    let evidence = collect_with(&coord, &FakeStore::default(), &FakeSources::default()).unwrap();
    let bytes = canonical_manifest(&evidence).unwrap();
    let name = manifest_name(&evidence, &digest(&bytes));
    coord.insert(&name, b"foreign");
    assert_code(persist(&coord, &evidence, limits()), Code::ManifestConflict);
}

#[test]
fn manifest_changed_readback_refuses() {
    let evidence = collect_with(
        &FakeStore::default(),
        &FakeStore::default(),
        &FakeSources::default(),
    )
    .unwrap();
    let coord = FakeStore {
        corrupt_readback: true,
        ..FakeStore::default()
    };
    assert_code(persist(&coord, &evidence, limits()), Code::ManifestReadback);
}

#[test]
fn empty_qualified_domain_persists_exact_manifest_and_adopts_identically() {
    let coord = FakeStore::default();
    let operations = FakeStore::default();
    operations.insert("o/operations/other/intent.json", b"other");
    let evidence = collect_with(&coord, &operations, &FakeSources::default()).unwrap();
    let manifest = persist(&coord, &evidence, limits()).unwrap();
    let bytes = canonical_manifest(&evidence).unwrap();
    assert_eq!(manifest.revision, digest(&bytes));
    assert_eq!(manifest.reference.digest, digest(&bytes));
    assert_eq!(
        coord
            .get(&manifest.reference.name, limits().manifest_bytes)
            .unwrap()
            .bytes,
        bytes
    );
    assert_eq!(manifest.reference.etag, "actual-etag");
    assert_eq!(persist(&coord, &evidence, limits()).unwrap(), manifest);
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["schema"], "vlite.no-reader-inventory/1");
    for member in ["readers", "successors", "inflight", "restores", "raw_pins"] {
        assert_eq!(value["empty_memberships"][member], serde_json::json!([]));
    }
    assert_eq!(value["scans"].as_array().unwrap().len(), 4);
    assert_eq!(coord.calls.lock().unwrap().len(), 1);
}
