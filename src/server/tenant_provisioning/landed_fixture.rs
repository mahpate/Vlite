use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef, WriterProfile},
    cloud_backup::{ObjectStore, fake::Memory},
    credentials, tenants,
};
use std::sync::Arc;

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const NOW: u64 = 1_700_000_000_000;

pub(in crate::server) struct Landed {
    memory: Arc<Memory>,
    operations: Operations,
    objects: Objects,
    intent: Intent,
    landed: TransferLanded,
}

/// The operations side of a landed transfer: one store holding the control
/// state, with [`TENANT`], and the operations journal.
struct Stores {
    memory: Arc<Memory>,
    deployments: Deployments,
    objects: Objects,
    operations: Operations,
}

impl Stores {
    fn new() -> Self {
        let memory = Arc::new(Memory::default());
        let deployments = Deployments::new(memory.clone(), "control/state.json", "ops");
        let objects = Objects::new(memory.clone(), "control/state.json");
        let operations = Operations::new(memory.clone(), "ops");
        let (credentials, _) = credentials::tests::issued(&[], 0x77);
        objects
            .create(
                Snapshot::import(
                    &credentials,
                    Some(&tenants::Store::for_test(vec![tenants::Tenant::for_test(
                        TENANT, None,
                    )])),
                )
                .unwrap(),
                NOW,
            )
            .unwrap();
        Self {
            memory,
            deployments,
            objects,
            operations,
        }
    }

    /// T of [`TENANT`] over the authority in `store` under `prefix`, from
    /// `transfer::report` on: accepted, checked, reserved, bound, worked,
    /// recorded and read back landed.
    fn transfer(self, store: Arc<dyn ObjectStore>, prefix: &str) -> Landed {
        let Self {
            memory,
            deployments,
            objects,
            operations,
        } = self;
        let authority = transfer::Authority::new(store, prefix, "https://target.example/container");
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
        let intent = operations
            .accept("admin", "transfer", &payload, &[], NOW)
            .unwrap()
            .intent;
        let Payload::Transfer { target, .. } = &intent.payload else {
            unreachable!()
        };
        let marked = transfer::check(&authority, TENANT, target).unwrap();
        transfer::reserve(&operations, &objects, &intent, &marked, NOW).unwrap();
        transfer::bind(&operations, &objects, &authority, &intent).unwrap();
        let transferred = transfer::work(
            deployments.slots(),
            &operations,
            &authority,
            &intent,
            "prefix",
        )
        .unwrap();
        transfer::record(&operations, &intent, &transferred).unwrap();
        let landed = transfer::landed(&operations, &intent).unwrap().unwrap();
        Landed {
            memory,
            operations,
            objects,
            intent,
            landed,
        }
    }
}

impl Landed {
    pub(in crate::server) fn new() -> Self {
        let stores = Stores::new();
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
        stores.transfer(target_store, "authority/")
    }

    /// DD-009 E7 packet A (CR-A-1): T over the caller's authority. `store`
    /// holds, under `prefix`, a disposable-v1 record that a writer serves
    /// with a head; T moves it to E+1 with that head as its base, so a test
    /// can build the successor's claim, first head and admission over T's
    /// real record. Nothing here creates, claims or advances that record.
    pub(in crate::server) fn over(store: Arc<dyn ObjectStore>, prefix: &str) -> Self {
        Stores::new().transfer(store, prefix)
    }

    pub(in crate::server) fn memory(&self) -> &Arc<Memory> {
        &self.memory
    }
    pub(in crate::server) fn operations(&self) -> &Operations {
        &self.operations
    }
    pub(in crate::server) fn objects(&self) -> &Objects {
        &self.objects
    }
    pub(in crate::server) fn intent(&self) -> &Intent {
        &self.intent
    }
    pub(in crate::server) fn landed(&self) -> &TransferLanded {
        &self.landed
    }
    pub(in crate::server) fn claim(&self, attempt: &str) -> Result<SuffixOwned, ApiError> {
        self.operations.claim_suffix(
            &self.objects,
            &self.intent,
            attempt,
            &self.landed,
            &self
                .operations
                .suffix_predecessor(&self.intent.operation_id)?,
        )
    }
}

#[test]
fn over_transfers_the_callers_authority_and_nothing_else() {
    let store = Arc::new(Memory::default());
    let authority = AuthorityStore::new(store.clone(), "callers/".into());
    let created = authority
        .create_profiled(
            "installation",
            "scope",
            "0123456789abcdef",
            Some(WriterProfile::DisposableV1),
        )
        .unwrap();
    let (claim, claimed) = authority.claim(&created, 7).unwrap();
    let head = HeadRef {
        epoch: 1,
        set_id: "20261203T000000Z-0123456789abcdef".into(),
        manifest_sha256: "1".repeat(64),
        index_sha256: Some("2".repeat(64)),
        sequence: 3,
        chain_sha256: "4".repeat(64),
    };
    authority
        .advance_head(&claim, &claimed, head.clone())
        .unwrap();
    let before = authority.read().unwrap().record;
    let lab = Landed::over(store, "callers/");
    let record = lab.landed().record();
    assert_eq!(
        record.epoch,
        before.epoch + 1,
        "T moves the caller's epoch once"
    );
    assert_eq!(record.phase, crate::server::authority::Phase::Recovering);
    assert_eq!(record.writer_id, None, "and claims nothing");
    assert_eq!(record.head, None);
    assert_eq!(record.base, Some(head), "the caller's head, never advanced");
    assert_eq!(
        (
            &record.installation_id,
            &record.scope_id,
            &record.lineage,
            &record.writer_profile
        ),
        (
            &before.installation_id,
            &before.scope_id,
            &before.lineage,
            &before.writer_profile
        )
    );
    assert_eq!(
        &authority.read().unwrap().record,
        record,
        "T's record is live"
    );
    assert!(lab.claim("attempt").is_ok(), "the suffix claims over it");
}

/// DD-009 E7 item 9: E6's seal and release D2 interleavings on the real emulator.
#[path = "e6_azurite_tests.rs"]
mod e6_azurite;
