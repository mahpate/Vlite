use super::*;
use crate::server::{
    authority::{self, AuthorityStore},
    cloud_backup::{
        self as cloud, ObjectStore,
        fake::{Fault, Memory, Op},
    },
    failover::operations::phase_two::lifecycle::store_id,
    image_quarantine::{Context, MeasurementProfile, Peak, Reservation},
    tenant_provisioning::landed_fixture::Landed,
    writer_authority::image::{
        self, AttemptRecord, BaseRef, Receipt,
        history::{self, ClaimRequest, Provenance, Registration},
    },
};
use std::{path::PathBuf, sync::Arc};

struct Fixture {
    landed: Landed,
    memory: Arc<Memory>,
    sets: cloud::Sets,
    target: cloud::Target,
    context: Context,
    epoch: PathBuf,
    receipt: Receipt,
    _root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let landed = Landed::new();
        let record = landed.landed().record();
        let memory = Arc::new(Memory::default());
        let target: cloud::Target = serde_json::from_value(serde_json::json!({
            "account": "vlitebackup", "container": "vlite-data",
            "coordination_container": "vlite-meta", "prefix": "authority/"
        }))
        .unwrap();
        let sets = cloud::Sets::new(memory.clone(), memory.clone(), false, target.prefix.clone());
        memory.set_raw(
            "authority/authority.json",
            &serde_json::to_vec(record).unwrap(),
        );
        let store = AuthorityStore::new(memory.clone(), target.prefix.clone());
        let prepared = store.read().unwrap();
        let (claim, _) = store.claim(&prepared, 42).unwrap();
        let base = record.base.as_ref().unwrap();
        let attempt = AttemptRecord {
            installation_id: record.installation_id.clone(),
            scope_id: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            target: target.clone(),
            epoch: record.epoch,
            nonce: "12".repeat(16),
            revision: record.revision.clone(),
            etag: prepared.etag,
            base: BaseRef {
                set_id: base.set_id.clone(),
                epoch: base.epoch,
                sequence: base.sequence,
                manifest_sha256: base.manifest_sha256.clone(),
            },
        };
        let receipt = Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt,
            writer_id: claim.writer_id,
            claim_epoch: claim.epoch,
            claim_revision: claim.revision,
            claimed_unix_ms: 42,
        };
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: record.installation_id.clone(),
            scope: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            store_prefix: target.prefix.clone(),
            measurement: Some(MeasurementProfile {
                measurement_profile_id: "s-fixture.1".into(),
                capacity_profile_digest: "a".repeat(64),
            }),
        };
        let root = tempfile::tempdir().unwrap();
        let epoch = root
            .path()
            .join(image::fingerprint(
                &record.installation_id,
                &record.scope_id,
                &record.lineage,
            ))
            .join(format!("e-{:020}", record.epoch));
        std::fs::create_dir_all(epoch.join(history::HISTORY)).unwrap();
        let fixture = Self {
            landed,
            memory,
            sets,
            target,
            context,
            epoch,
            receipt,
            _root: root,
        };
        fixture.publish_history();
        fixture.publish_receipt();
        fixture
    }

    fn adapter(&self) -> StartupAdapter {
        StartupAdapter::new(
            self.sets.clone(),
            self.target.clone(),
            store_id(&self.target).unwrap(),
            self.context.clone(),
            self.epoch.clone(),
        )
    }

    fn name(&self) -> String {
        image::coordination_name(
            &self.target.prefix,
            self.receipt.claim_epoch,
            image::CLAIM_FILE,
        )
    }

    fn publish_receipt(&self) {
        let bytes = serde_json::to_vec(&self.receipt).unwrap();
        image::decode_claim_receipt(&bytes).unwrap();
        self.memory.set_raw(&self.name(), &bytes);
    }

    fn publish_history(&self) {
        let attempt = &self.receipt.attempt;
        let registration = Registration::new(
            attempt.clone(),
            self.context.clone(),
            &"b".repeat(32),
            &Reservation {
                id: "c".repeat(32),
                sample_revision: 1,
                peak: Peak {
                    additional_bytes: 4096,
                    inodes: 4,
                },
            },
            &Provenance {
                process: history::Process::Unavailable,
                replica: None,
                binary_sha256: "d".repeat(64),
            },
            1,
        );
        let request = ClaimRequest {
            schema: history::CLAIM_REQUEST_SCHEMA.into(),
            operation_id: registration.operation_id.clone(),
            nonce: attempt.nonce.clone(),
            epoch: attempt.epoch,
            revision: attempt.revision.clone(),
            etag: attempt.etag.clone(),
            requested_unix_ms: 2,
        };
        let directory = self.epoch.join(history::HISTORY);
        std::fs::write(
            directory.join(format!("{}.json", attempt.nonce)),
            serde_json::to_vec(&registration).unwrap(),
        )
        .unwrap();
        std::fs::write(
            directory.join(format!("{}.claim.json", attempt.nonce)),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        assert_eq!(history::read(&self.epoch).unwrap().len(), 1);
    }

    fn claim(&self) -> Result<contract::StartupBinding, PortError> {
        self.adapter().claim(self.landed.landed())
    }

    fn pending(&self, category: &str) {
        match self.claim() {
            Err(PortError::Pending(reason)) => assert_eq!(reason.category, category),
            Err(PortError::Refused(error)) => panic!("unexpected refusal: {}", error.code),
            _ => panic!("expected Pending({category})"),
        }
    }

    fn advance_head(&self) {
        let store = AuthorityStore::new(self.memory.clone(), self.target.prefix.clone());
        let observed = store.read().unwrap();
        let mut head = self.landed.landed().record().base.clone().unwrap();
        head.epoch = self.receipt.claim_epoch;
        head.index_sha256 = None;
        store
            .advance_head(
                &authority::Claim {
                    writer_id: self.receipt.writer_id.clone(),
                    epoch: self.receipt.claim_epoch,
                    revision: self.receipt.claim_revision.clone(),
                },
                &observed,
                head,
            )
            .unwrap();
    }
}

#[test]
fn canonical_s2_claim_succeeds_without_a_first_head() {
    let f = Fixture::new();
    let binding = f
        .claim()
        .unwrap_or_else(|_| panic!("canonical S2 claim must succeed"));
    let blob = f.memory.get(&f.name(), 64 * 1024).unwrap();
    assert_eq!(
        binding,
        contract::StartupBinding {
            claim: contract::ReceiptRef {
                locator: f.name(),
                digest: cloud::sha_hex(&blob.bytes),
                revision: blob.etag,
            },
            epoch: f.receipt.claim_epoch,
            writer: f.receipt.writer_id.clone(),
            nonce: f.receipt.attempt.nonce.clone(),
            first_head: None,
        }
    );
}

#[test]
fn absent_claim_is_pending_and_does_not_allocate_or_reclaim() {
    let f = Fixture::new();
    f.memory.remove(&f.name());
    let authority = f.memory.get("authority/authority.json", 64 * 1024).unwrap();
    let names = f.memory.names();
    let history = history::read(&f.epoch).unwrap();
    f.pending("Missing");
    let after = f.memory.get("authority/authority.json", 64 * 1024).unwrap();
    assert_eq!(authority.bytes, after.bytes);
    assert_eq!(authority.etag, after.etag);
    assert_eq!(f.memory.names(), names);
    assert_eq!(history::read(&f.epoch).unwrap(), history);
    assert_eq!(
        std::fs::read_dir(&f.epoch).unwrap().count(),
        1,
        "the observer must not allocate an attempt"
    );
}

#[test]
fn oversized_and_malformed_claims_are_pending_invalid() {
    for bytes in [vec![b' '; 64 * 1024 + 1], b"{broken".to_vec()] {
        let f = Fixture::new();
        f.memory.set_raw(&f.name(), &bytes);
        f.pending("Invalid");
    }
}

#[test]
fn changed_claim_etag_is_pending_even_when_bytes_are_identical() {
    let f = Fixture::new();
    let memory = f.memory.clone();
    let name = f.name();
    f.memory.hook(Op::Get, "authority.json", move || {
        let bytes = memory.raw(&name).unwrap();
        memory.set_raw(&name, &bytes);
    });
    f.pending("Changed");
}

#[test]
fn wrong_full_writer_with_the_same_prefix_is_not_accepted() {
    let mut f = Fixture::new();
    let tail = if f.receipt.writer_id.ends_with('a') {
        "b"
    } else {
        "a"
    };
    f.receipt.writer_id.replace_range(31.., tail);
    f.publish_receipt();
    f.pending("Invalid");
}

#[test]
fn another_nonce_at_the_same_epoch_is_not_accepted() {
    let mut f = Fixture::new();
    f.receipt.attempt.nonce = "34".repeat(16);
    f.publish_receipt();
    f.pending("Invalid");
}

#[test]
fn wrong_target_native_t_revision_and_base_are_not_accepted() {
    for field in [
        "target",
        "revision",
        "set",
        "base_epoch",
        "sequence",
        "manifest",
    ] {
        let mut f = Fixture::new();
        match field {
            "target" => f.receipt.attempt.target.container = "another-data".into(),
            "revision" => f.receipt.attempt.revision = "f".repeat(32),
            "set" => f.receipt.attempt.base.set_id = "20261202T000000Z-abcdef0123456789".into(),
            "base_epoch" => f.receipt.attempt.base.epoch = 0,
            "sequence" => f.receipt.attempt.base.sequence += 1,
            "manifest" => f.receipt.attempt.base.manifest_sha256 = "f".repeat(64),
            _ => unreachable!(),
        }
        // Make history agree: the independent T/target comparison must refuse.
        if field == "base_epoch" {
            f.memory
                .set_raw(&f.name(), &serde_json::to_vec(&f.receipt).unwrap());
        } else {
            f.publish_history();
            f.publish_receipt();
        }
        f.pending("Invalid");
    }
}

#[test]
fn later_authority_head_movement_does_not_require_ts_old_etag_or_revision() {
    let f = Fixture::new();
    f.advance_head();
    let live = AuthorityStore::new(f.memory.clone(), f.target.prefix.clone())
        .read()
        .unwrap();
    assert_ne!(live.etag, f.receipt.attempt.etag);
    assert_ne!(live.record.revision, f.receipt.attempt.revision);
    assert_ne!(live.record.revision, f.receipt.claim_revision);
    assert!(
        f.claim().is_ok(),
        "an authentic claim survives head advancement"
    );
}

#[test]
fn missing_history_and_unreadable_authority_are_not_fencing_evidence() {
    let f = Fixture::new();
    std::fs::remove_file(
        f.epoch
            .join(history::HISTORY)
            .join(format!("{}.claim.json", f.receipt.attempt.nonce)),
    )
    .unwrap();
    f.pending("Missing");

    let f = Fixture::new();
    f.memory
        .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
    f.pending("Unreadable");
}

#[test]
fn only_a_higher_authority_epoch_is_a_definite_fencing_refusal() {
    let f = Fixture::new();
    let store = AuthorityStore::new(f.memory.clone(), f.target.prefix.clone());
    let observed = store.read().unwrap();
    store
        .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
        .unwrap();
    assert!(matches!(
        f.claim(),
        Err(PortError::Refused(error)) if error.code == "writer_fenced"
    ));
}

#[test]
fn store_prefix_and_history_context_must_match_the_trusted_inputs() {
    let f = Fixture::new();
    let adapter = StartupAdapter::new(
        f.sets.clone(),
        f.target.clone(),
        "https://wrong.example/container".into(),
        f.context.clone(),
        f.epoch.clone(),
    );
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(_))
    ));
    let mut context = f.context.clone();
    context
        .measurement
        .as_mut()
        .unwrap()
        .capacity_profile_digest = "e".repeat(64);
    let adapter = StartupAdapter::new(
        f.sets.clone(),
        f.target.clone(),
        store_id(&f.target).unwrap(),
        context,
        f.epoch.clone(),
    );
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(_))
    ));
    let sets = cloud::Sets::new(f.memory.clone(), f.memory.clone(), false, "wrong/".into());
    let adapter = StartupAdapter::new(
        sets,
        f.target.clone(),
        store_id(&f.target).unwrap(),
        f.context.clone(),
        f.epoch.clone(),
    );
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(_))
    ));
}
