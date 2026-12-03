use super::*;
use crate::server::{
    authority::{AuthorityStore, HeadRef, WriterProfile},
    cloud_backup::fake::Memory,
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

impl Landed {
    pub(in crate::server) fn new() -> Self {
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
        Self {
            memory,
            operations,
            objects,
            intent,
            landed,
        }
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
