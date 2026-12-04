//! Resource fencing and explicit missing-producer Pending evidence.

use super::super::records::{ObjectRecordStore, RecordOwnership};
use super::*;
use crate::server::cloud_backup::{
    Blob, Cond, ObjectStore, StoreError,
    fake::{Memory, Op},
};

struct CurrentOwner;

impl RecordOwnership for CurrentOwner {
    fn check(&self, _: &Lifecycle) -> Evidence<()> {
        Ok(())
    }
}

fn classification() -> Classification {
    let (lifecycle, fake) = super::super::tests::fixture();
    match super::super::tests::run(&lifecycle, &fake).completion {
        Completion::Complete(receipt) => receipt.record().classification.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn acting_append_requires_resource_fence_installation() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    assert_eq!(
        store.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    assert!(memory.names().is_empty());
}

#[test]
fn takeover_retires_old_owner_at_store_request_not_callback() {
    let memory = std::sync::Arc::new(Memory::default());
    let old = classification();
    let store = ObjectRecordStore::fenced(
        memory.as_ref(),
        "authority/",
        old.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&old.lifecycle).unwrap();
    let mut successor = old.lifecycle.clone();
    successor.owner = "successor-owner".into();
    successor.fence += 1;
    let backend = memory.clone();
    memory.hook(Op::Put, "/head", move || {
        let takeover = ObjectRecordStore::fenced(
            backend.as_ref(),
            "authority/",
            successor.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        takeover.take_over(&successor).unwrap();
    });
    assert_eq!(store.append(&old, digest(&old)), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
    assert!(
        memory
            .names()
            .iter()
            .any(|name| name.contains("/payloads/"))
    );
}

fn identity() -> contract::SuffixIdentity {
    contract::SuffixIdentity {
        tenant: "0".repeat(32),
        operation_id: "1".repeat(32),
        phase_two_id: "2".repeat(64),
        request_digest: "3".repeat(64),
        target_digest: "4".repeat(64),
        authority_store_id: "store".into(),
        authority_prefix: "authority/".into(),
        lifecycle_generation: 1,
        attempt: "attempt".into(),
        fence: 1,
        reservation_id: "reservation".into(),
        reservation_generation: 1,
        transfer_receipt: "5".repeat(64),
        context_digest: "6".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

#[test]
fn missing_fleet_membership_is_pending_not_an_empty_roster() {
    assert!(matches!(
        ClassificationAdapter::unwired().rounds(&identity()),
        Err(PortError::Pending(reason))
            if reason.category == "Missing"
                && reason.subject.contains("authoritative closed operation volume membership")
    ));
    let sources = RoundSources::unwired();
    assert!(matches!(sources.roster(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.authority(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.dependencies(), Err(Unknown::Missing(_))));
    assert!(matches!(sources.protections(), Err(Unknown::Missing(_))));
}

#[test]
fn all_unknown_categories_remain_distinct_pending_reasons() {
    for (unknown, expected) in [
        (Unknown::Missing("member"), "Missing"),
        (Unknown::Unreadable("member"), "Unreadable"),
        (Unknown::Invalid("member"), "Invalid"),
        (Unknown::Changed, "Changed"),
        (Unknown::Persistence, "Persistence"),
        (Unknown::Capacity, "Capacity"),
    ] {
        let reason = pending(unknown, "retained-volume/round");
        assert_eq!(reason.category, expected);
        assert!(reason.subject.starts_with("retained-volume/round: "));
    }
}

struct Boundary(Classification);

impl AuthorityView for Boundary {
    fn authority(&self) -> Evidence<Authority> {
        Ok(self.0.authority.clone())
    }
    fn dependencies(&self) -> Evidence<Dependencies> {
        Ok(self.0.dependencies.clone())
    }
}

#[test]
fn exact_readback_requires_index_full_lifecycle_and_current_boundary() {
    let memory = Memory::default();
    let record = classification();
    let store = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&record.lifecycle).unwrap();
    store.append(&record, digest(&record)).unwrap();
    let exact = || {
        store.read_exact(
            digest(&record),
            &record.lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        )
    };
    assert_eq!(exact().unwrap().classification, record);
    for field in [
        "operation",
        "generation",
        "owner",
        "fence",
        "reservation",
        "reservation_generation",
        "transfer_digest",
        "successor_head",
        "round",
    ] {
        let mut lifecycle = serde_json::to_value(&record.lifecycle).unwrap();
        if lifecycle[field].is_number() {
            lifecycle[field] = (lifecycle[field].as_u64().unwrap() + 1).into();
        } else {
            lifecycle[field] = "changed".into();
        }
        let lifecycle: Lifecycle = serde_json::from_value(lifecycle).unwrap();
        assert_eq!(
            store.read_exact(
                digest(&record),
                &lifecycle,
                &record.dependencies,
                &Boundary(record.clone()),
            ),
            Err(Unknown::Changed),
            "{field}"
        );
    }
    for field in [
        "authority_etag",
        "roster_revision",
        "pin_revision",
        "upload_revision",
        "process_revision",
        "lifecycle_revision",
        "capacity_revision",
        "operation_digest",
        "inventory_digest",
        "evidence_digest",
    ] {
        let mut changed = record.clone();
        let mut dependencies = serde_json::to_value(&record.dependencies).unwrap();
        if dependencies[field].is_number() {
            dependencies[field] = (dependencies[field].as_u64().unwrap() + 1).into();
        } else {
            dependencies[field] = "changed".into();
        }
        changed.dependencies = serde_json::from_value(dependencies).unwrap();
        assert_eq!(
            store.read_exact(
                digest(&record),
                &record.lifecycle,
                &record.dependencies,
                &Boundary(changed),
            ),
            Err(Unknown::Changed),
            "{field}"
        );
    }
    let mut lifecycle = record.lifecycle.clone();
    lifecycle.reader = ReaderRequirement::NoReadersRequired("changed-k3".into());
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    lifecycle = record.lifecycle.clone();
    lifecycle.successor.nonce = Nonce::from_bytes(&[99; 16]).unwrap();
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    lifecycle = record.lifecycle.clone();
    lifecycle.context.lineage = "other-lineage".into();
    assert_eq!(
        store.read_exact(
            digest(&record),
            &lifecycle,
            &record.dependencies,
            &Boundary(record.clone()),
        ),
        Err(Unknown::Changed)
    );
    let head = memory
        .names()
        .into_iter()
        .find(|n| n.ends_with("/head"))
        .unwrap();
    memory.remove(&head);
    assert_eq!(exact(), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&record)), Err(Unknown::Persistence));
}

#[test]
fn legacy_bytes_and_no_resume_history_survive_fenced_takeover() {
    let memory = Memory::default();
    let record = classification();
    let legacy = ObjectRecordStore::new(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    legacy.append(&record, digest(&record)).unwrap();
    let original: Vec<_> = memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect();
    let head = original
        .iter()
        .find(|(name, _)| name.ends_with("/head"))
        .unwrap();
    let head_json: serde_json::Value = serde_json::from_slice(&head.1).unwrap();
    assert_eq!(head_json.as_object().unwrap().len(), 1);
    assert_eq!(serde_json::to_vec(&head_json).unwrap(), head.1);
    let fenced = ObjectRecordStore::fenced(
        &memory,
        "authority/",
        record.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    assert_eq!(
        fenced.read_back(digest(&record)).unwrap().classification,
        record
    );
    assert_eq!(
        fenced.append(&record, digest(&record)),
        Err(Unknown::Changed)
    );
    fenced.take_over(&record.lifecycle).unwrap();
    assert_ne!(memory.raw(&head.0).unwrap(), head.1);
    for (name, bytes) in original.iter().filter(|(name, _)| !name.ends_with("/head")) {
        assert_eq!(memory.raw(name).as_ref(), Some(bytes));
    }
    let key = record.items[0].key.as_ref().unwrap();
    assert!(
        fenced
            .no_resume(&ProvisionalKey {
                context: key.context.clone(),
                epoch: key.epoch,
                nonce: key.nonce.clone(),
                root: record.items[0].root.clone(),
            })
            .unwrap()
    );
    assert_eq!(
        fenced.read_back(digest(&record)).unwrap().classification,
        record
    );
}

#[test]
fn takeover_lost_response_settlement_and_stale_reinstallation() {
    use crate::server::cloud_backup::fake::Fault;
    for fault in [Fault::Before, Fault::After] {
        let memory = Memory::default();
        let record = classification();
        let store = ObjectRecordStore::fenced(
            &memory,
            "authority/",
            record.lifecycle.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        memory.fault(Op::Put, "/head", fault, 0, 1);
        let result = store.take_over(&record.lifecycle);
        if fault == Fault::After {
            assert_eq!(result, Ok(()));
        } else {
            assert!(result.is_err());
            assert_eq!(
                store.append(&record, digest(&record)),
                Err(Unknown::Changed)
            );
        }

        store.take_over(&record.lifecycle).unwrap();
        store.append(&record, digest(&record)).unwrap();
        let mut next = record.lifecycle.clone();
        next.fence += 1;
        next.owner = "next-owner".into();
        store.take_over(&next).unwrap();
        assert_eq!(store.take_over(&record.lifecycle), Err(Unknown::Changed));
        assert_eq!(
            store.append(&record, digest(&record)),
            Err(Unknown::Changed)
        );
        assert_eq!(
            store.read_exact(
                digest(&record),
                &record.lifecycle,
                &record.dependencies,
                &Boundary(record.clone()),
            ),
            Err(Unknown::Changed)
        );
    }
}

type RequestHook = Box<dyn FnOnce() + Send>;

struct RequestPause {
    inner: std::sync::Arc<dyn ObjectStore>,
    before_head: std::sync::Mutex<Option<RequestHook>>,
}

impl ObjectStore for RequestPause {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.inner.get(name, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        let hook = if name.ends_with("/head") {
            self.before_head.lock().unwrap().take()
        } else {
            None
        };
        if let Some(hook) = hook {
            hook();
        }
        self.inner.put(name, bytes, cond)
    }

    fn download(&self, _: &str, _: &mut dyn std::io::Write, _: u64) -> Result<u64, StoreError> {
        panic!("classification cannot download")
    }

    fn put_file(&self, _: &str, _: &std::path::Path, _: Cond<'_>) -> Result<String, StoreError> {
        panic!("classification cannot upload files")
    }

    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("classification cannot delete")
    }

    fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
        panic!("classification cannot infer membership from a listing")
    }
}

#[test]
#[ignore = "needs loopback VLITE_AZURITE_BLOB_ENDPOINT and an existing VLITE_AZURITE_QUARANTINE_CONTAINER"]
fn azurite_old_owner_append_rejected_at_actual_store_request() {
    use crate::server::cloud_backup::{AuthMode, Target, azure};
    use base64::Engine as _;

    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap();
    let url = reqwest::Url::parse(&endpoint).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"), "emulator only");
    let target = Target {
        account: "devstoreaccount1".into(),
        container: std::env::var("VLITE_AZURITE_QUARANTINE_CONTAINER").unwrap(),
        coordination_container: None,
        prefix: format!(
            "packet-v-{}/",
            crate::server::cloud_backup::random_hex().unwrap()
        ),
        endpoint: Some(endpoint),
        auth: AuthMode::EmulatorSharedKey,
        client_id: None,
    };
    // Azurite's published development key, not a production credential.
    let key = base64::engine::general_purpose::STANDARD.decode(
                "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
            ).unwrap();
    let sets = azure::connect(&target, Some(key)).unwrap();
    let (inner, prefix) = sets.coordination();
    let backend = std::sync::Arc::new(RequestPause {
        inner,
        before_head: std::sync::Mutex::new(None),
    });
    let old = classification();
    let store = ObjectRecordStore::fenced(
        backend.as_ref(),
        &prefix,
        old.lifecycle.context.clone(),
        &CurrentOwner,
    )
    .unwrap();
    store.take_over(&old.lifecycle).unwrap();
    let mut next = old.clone();
    next.lifecycle.owner = "new-owner".into();
    next.lifecycle.fence += 1;
    let takeover_lifecycle = next.lifecycle.clone();
    let takeover_backend = backend.clone();
    let takeover_prefix = prefix.clone();
    *backend.before_head.lock().unwrap() = Some(Box::new(move || {
        let takeover = ObjectRecordStore::fenced(
            takeover_backend.as_ref(),
            &takeover_prefix,
            takeover_lifecycle.context.clone(),
            &CurrentOwner,
        )
        .unwrap();
        // This runs after A's final ownership check and before its real
        // conditional HTTP request; B installs and reads back before A resumes.
        takeover.take_over(&takeover_lifecycle).unwrap();
    }));
    assert_eq!(store.append(&old, digest(&old)), Err(Unknown::Changed));
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
    store.append(&next, digest(&next)).unwrap();
    assert_eq!(
        store
            .read_exact(
                digest(&next),
                &next.lifecycle,
                &next.dependencies,
                &Boundary(next.clone()),
            )
            .unwrap()
            .classification,
        next
    );
    assert_eq!(store.read_back(digest(&old)), Err(Unknown::Persistence));
}
