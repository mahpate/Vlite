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
            claimed_unix_ms: 43,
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
        self.adapter_with_history(Arc::new(LocalClaimHistory::new(self.epoch.clone())))
    }

    fn adapter_with_history(&self, history: Arc<dyn ClaimHistory>) -> StartupAdapter {
        StartupAdapter::new(
            self.sets.clone(),
            self.target.clone(),
            store_id(&self.target).unwrap(),
            self.context.clone(),
            history,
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
        assert!(
            history::read(&self.epoch)
                .unwrap()
                .iter()
                .any(|entry| entry.registration.attempt == *attempt)
        );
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

impl Fixture {
    /// A later transfer moves this lineage's authority past E+1.
    fn transfer_past(&self) -> authority::Observed {
        let store = AuthorityStore::new(self.memory.clone(), self.target.prefix.clone());
        let observed = store.read().unwrap();
        let later = store
            .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
            .unwrap();
        assert_eq!(later.record.epoch, self.landed.landed().epoch() + 1);
        later
    }

    fn fenced(&self) -> bool {
        matches!(
            self.claim(),
            Err(PortError::Refused(error)) if error.code == "writer_fenced"
        )
    }
}

/// S-3: once the authority is past E+1, nothing at E+1 can be admitted, so
/// missing or invalid claim evidence is the fence, not Pending.
#[test]
fn a_later_epoch_fences_even_without_valid_claim_evidence() {
    for variant in ["claim absent", "claim request absent", "claim malformed"] {
        let f = Fixture::new();
        match variant {
            "claim absent" => {
                f.memory.remove(&f.name());
            }
            "claim request absent" => {
                std::fs::remove_file(
                    f.epoch
                        .join(history::HISTORY)
                        .join(format!("{}.claim.json", f.receipt.attempt.nonce)),
                )
                .unwrap();
            }
            _ => {
                f.memory.set_raw(&f.name(), b"{broken");
            }
        }
        f.transfer_past();
        match f.claim() {
            Err(PortError::Refused(error)) if error.code == "writer_fenced" => {}
            Err(PortError::Pending(why)) => {
                panic!("{variant}: Pending {} {}", why.category, why.subject)
            }
            _ => panic!("{variant}: not the fence"),
        }
    }
}

/// S-3 fences only this lineage: another lineage's later epoch is no
/// evidence about E+1, so the claim stays Pending.
#[test]
fn a_foreign_lineage_at_a_later_epoch_stays_pending() {
    let f = Fixture::new();
    f.memory.remove(&f.name());
    let mut foreign = f.transfer_past().record;
    let lineage = u64::from_str_radix(&foreign.lineage, 16).unwrap() ^ 1;
    foreign.lineage = format!("{lineage:016x}");
    f.memory.set_raw(
        "authority/authority.json",
        &serde_json::to_vec(&foreign).unwrap(),
    );
    let read = AuthorityStore::new(f.memory.clone(), f.target.prefix.clone())
        .read()
        .unwrap();
    assert!(read.record.epoch > f.landed.landed().epoch());
    assert_ne!(read.record.lineage, f.landed.landed().record().lineage);
    f.pending("Missing");
}

/// S-3 fences only on an authority it read: an unreadable re-read keeps
/// the Pending, though the same authority, once readable, is the fence.
#[test]
fn an_unreadable_fence_read_stays_pending() {
    let f = Fixture::new();
    f.memory.remove(&f.name());
    f.transfer_past();
    f.memory
        .fault(Op::Get, "authority.json", Fault::Refuse, 0, 1);
    f.pending("Missing");
    assert!(f.fenced(), "the readable authority past E+1 is the fence");
}

#[test]
fn store_prefix_and_history_context_must_match_the_trusted_inputs() {
    let f = Fixture::new();
    let adapter = StartupAdapter::new(
        f.sets.clone(),
        f.target.clone(),
        "https://wrong.example/container".into(),
        f.context.clone(),
        Arc::new(LocalClaimHistory::new(f.epoch.clone())),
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
        Arc::new(LocalClaimHistory::new(f.epoch.clone())),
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
        Arc::new(LocalClaimHistory::new(f.epoch.clone())),
    );
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(_))
    ));
}

#[test]
fn receipt_audit_timestamp_can_be_much_later_than_the_claim() {
    let mut f = Fixture::new();
    f.receipt.claimed_unix_ms = 9_000_000;
    f.publish_receipt();
    assert!(f.claim().is_ok());
}

#[test]
fn store_identity_ignores_auth_mode_and_client_id() {
    let f = Fixture::new();
    let mut attempt = f.target.clone();
    attempt.auth = cloud::AuthMode::EmulatorSharedKey;
    assert!(same_store(&attempt, &f.target));

    let mut attempt = f.target.clone();
    attempt.client_id = Some("12345678-1234-1234-1234-123456789abc".into());
    assert!(same_store(&attempt, &f.target));
}

#[test]
fn claim_authenticated_with_another_client_id_is_observed() {
    let mut f = Fixture::new();
    f.receipt.attempt.target.client_id = Some("12345678-1234-1234-1234-123456789abc".into());
    f.publish_history();
    f.publish_receipt();
    assert!(f.claim().is_ok());
}

#[test]
fn each_store_identity_field_mismatch_is_pending_invalid_claim_binding() {
    for field in [
        "endpoint",
        "account",
        "container",
        "coordination_container",
        "prefix",
    ] {
        let mut f = Fixture::new();
        let target = &mut f.receipt.attempt.target;
        match field {
            // Explicit and implicit public endpoints are both valid; the
            // byte-exact identity comparison deliberately fails closed.
            "endpoint" => {
                target.endpoint = Some("https://vlitebackup.blob.core.windows.net".into());
            }
            "account" => target.account = "anotheraccount".into(),
            "container" => target.container = "another-data".into(),
            "coordination_container" => {
                target.coordination_container = Some("another-meta".into());
            }
            "prefix" => target.prefix = "another/".into(),
            _ => unreachable!(),
        }
        let mut registered = history::read(&f.epoch).unwrap().remove(0);
        registered.registration.attempt = f.receipt.attempt.clone();
        f.publish_receipt();
        let adapter = f.adapter_with_history(f.fake_history(Ok(registered)));
        assert!(
            matches!(
                adapter.claim(f.landed.landed()),
                Err(PortError::Pending(reason))
                    if reason.category == "Invalid" && reason.subject == "claim binding"
            ),
            "{field}"
        );
    }
}

struct FakeClaimHistory {
    expected_nonce: String,
    result: Evidence<ClaimEvidence>,
}

impl ClaimHistory for FakeClaimHistory {
    fn registered(&self, nonce: &str) -> Evidence<ClaimEvidence> {
        assert_eq!(nonce, self.expected_nonce);
        self.result.clone()
    }
}

impl Fixture {
    fn fake_history(&self, result: Evidence<history::Registered>) -> Arc<dyn ClaimHistory> {
        self.fake(result.map(ClaimEvidence::local))
    }

    fn fake(&self, result: Evidence<ClaimEvidence>) -> Arc<dyn ClaimHistory> {
        Arc::new(FakeClaimHistory {
            expected_nonce: self.receipt.attempt.nonce.clone(),
            result,
        })
    }

    /// The member producer 1 links for this fixture's attempt, and its
    /// published claim request (the local twin's fields).
    fn member(&self) -> (Member, ClaimRequest) {
        let attempt = &self.receipt.attempt;
        let member = Member {
            schema: membership::MEMBER_SCHEMA.into(),
            seq: 1,
            prior: None,
            epoch: attempt.epoch,
            nonce: attempt.nonce.clone(),
            operation_id: format!("start-{}", attempt.nonce),
            child: format!("a-{}", attempt.nonce),
            context: self.context.clone(),
            volume: "b".repeat(32),
            replica: None,
            process: history::Process::Unavailable,
            binary_sha256: "d".repeat(64),
            expected: membership::Expected {
                revision: attempt.revision.clone(),
                etag: attempt.etag.clone(),
                base: attempt.base.clone(),
            },
            registered_unix_ms: 1,
        };
        let request = ClaimRequest {
            schema: history::CLAIM_REQUEST_SCHEMA.into(),
            operation_id: member.operation_id.clone(),
            nonce: member.nonce.clone(),
            epoch: member.epoch,
            revision: member.expected.revision.clone(),
            etag: member.expected.etag.clone(),
            requested_unix_ms: 2,
        };
        (member, request)
    }

    fn central(&self) -> StartupAdapter {
        self.adapter_with_history(Arc::new(MembershipClaimHistory::new(
            self.sets.clone(),
            self.landed.landed().epoch(),
        )))
    }

    /// Producer 1 links an attempt of E with `nonce`, as a start does
    /// before its reservation (dd009-s2-membership.md section 6), on the
    /// real ledger in the fixture's coordination store.
    fn register(&self, nonce: &str, context: Context) -> Membership<'_> {
        let (member, _) = self.member();
        let membership =
            Membership::open(self.memory.as_ref(), &self.target.prefix, member.epoch).unwrap();
        membership
            .register(membership::MemberDraft {
                nonce: nonce.into(),
                context,
                volume: member.volume,
                provenance: Provenance {
                    process: member.process,
                    replica: member.replica,
                    binary_sha256: member.binary_sha256,
                },
                expected: member.expected,
                registered_unix_ms: member.registered_unix_ms,
            })
            .unwrap();
        membership
    }

    /// Producer 1's frozen wire format (dd009-s2-membership.md section 3),
    /// written by hand: this attempt linked as member 1 of E under an open
    /// head, with its claim request holding exactly the local twin's bytes.
    fn link_member(&self) {
        let (member, request) = self.member();
        let membership =
            Membership::open(self.memory.as_ref(), &self.target.prefix, member.epoch).unwrap();
        let bytes = serde_json::to_vec(&member).unwrap();
        self.memory.set_raw(&membership.member_name(1), &bytes);
        let head = membership::Head {
            schema: membership::HEAD_SCHEMA.into(),
            epoch: member.epoch,
            tip: Some(cloud::sha_hex(&bytes)),
            count: 1,
            seal: None,
        };
        self.memory
            .set_raw(&membership.head_name(), &serde_json::to_vec(&head).unwrap());
        let twin = std::fs::read(
            self.epoch
                .join(history::HISTORY)
                .join(format!("{}.claim.json", member.nonce)),
        )
        .unwrap();
        assert_eq!(twin, serde_json::to_vec(&request).unwrap());
        self.memory
            .set_raw(&membership.claim_name(&member.nonce), &twin);
    }
}

#[test]
fn history_seam_missing_and_unreadable_are_pending_never_fencing() {
    let f = Fixture::new();
    for (error, category) in [
        (Unknown::Missing("attempt history"), "Missing"),
        (Unknown::Unreadable("attempt history"), "Unreadable"),
        (Unknown::Invalid("attempt history"), "Invalid"),
        (Unknown::Changed, "Changed"),
        (Unknown::Persistence, "Persistence"),
        (Unknown::Capacity, "Capacity"),
    ] {
        let adapter = f.adapter_with_history(f.fake_history(Err(error)));
        assert!(matches!(
            adapter.claim(f.landed.landed()),
            Err(PortError::Pending(reason))
                if reason.category == category && reason.subject == "attempt history"
        ));
    }
}

#[test]
fn history_seam_another_nonces_registration_is_pending_invalid() {
    let f = Fixture::new();
    let mut registered = history::read(&f.epoch).unwrap().remove(0);
    registered.registration.attempt.nonce = "34".repeat(16);
    let adapter = f.adapter_with_history(f.fake_history(Ok(registered)));
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(reason))
            if reason.category == "Invalid" && reason.subject == "claim history"
    ));
}

#[test]
fn history_seam_result_is_the_only_history_input() {
    let f = Fixture::new();
    let registered = history::read(&f.epoch).unwrap().remove(0);
    let directory = f.epoch.join(history::HISTORY);
    std::fs::remove_file(directory.join(format!("{}.json", f.receipt.attempt.nonce))).unwrap();
    std::fs::remove_file(directory.join(format!("{}.claim.json", f.receipt.attempt.nonce)))
        .unwrap();
    std::fs::remove_dir(directory).unwrap();
    f.pending("Missing");
    let adapter = f.adapter_with_history(f.fake_history(Ok(registered)));
    assert!(adapter.claim(f.landed.landed()).is_ok());

    let f = Fixture::new();
    let mut registered = history::read(&f.epoch).unwrap().remove(0);
    registered.claim = None;
    let adapter = f.adapter_with_history(f.fake_history(Ok(registered)));
    assert!(matches!(
        adapter.claim(f.landed.landed()),
        Err(PortError::Pending(reason))
            if reason.category == "Missing" && reason.subject == "claim request"
    ));
}

#[test]
fn local_history_looks_up_the_requested_nonce_not_the_first_registration() {
    let mut f = Fixture::new();
    f.receipt.attempt.nonce = "01".repeat(16);
    f.publish_history();
    f.receipt.attempt.nonce = "12".repeat(16);
    // Both registrations are valid; the canonical receipt names the second.
    assert_eq!(history::read(&f.epoch).unwrap().len(), 2);
    assert!(f.claim().is_ok());
}

/// Producer 1's member, mapped as `MembershipClaimHistory` maps it,
/// corroborates the receipt as the local history does: the same binding,
/// with no local history at all.
#[test]
fn central_evidence_corroborates_the_claim() {
    let f = Fixture::new();
    let local = f
        .claim()
        .unwrap_or_else(|_| panic!("the local history corroborates"));
    std::fs::remove_dir_all(f.epoch.join(history::HISTORY)).unwrap();
    let (member, request) = f.member();
    let central = f
        .adapter_with_history(f.fake(Ok(ClaimEvidence::central(member, Some(request)))))
        .claim(f.landed.landed())
        .unwrap_or_else(|_| panic!("a linked member with its request corroborates"));
    assert_eq!(central, local);
}

/// Either reader's evidence corroborates only the receipt's exact attempt:
/// the nonce and its start operation, E, the authority observation its
/// claim CAS conditions on, the base and the trusted context.
#[test]
fn claim_evidence_must_name_the_receipts_attempt() {
    for field in [
        "nonce",
        "operation_id",
        "epoch",
        "revision",
        "etag",
        "base",
        "context",
    ] {
        let f = Fixture::new();
        let (member, request) = f.member();
        let mut evidence = ClaimEvidence::central(member, Some(request));
        match field {
            "nonce" => evidence.nonce = "34".repeat(16),
            "operation_id" => evidence.operation_id = format!("start-{}", "34".repeat(16)),
            "epoch" => evidence.epoch += 1,
            "revision" => evidence.revision = "f".repeat(32),
            "etag" => evidence.etag = "\"another\"".into(),
            "base" => evidence.base.sequence += 1,
            "context" => {
                evidence
                    .context
                    .measurement
                    .as_mut()
                    .unwrap()
                    .capacity_profile_digest = "e".repeat(64);
            }
            _ => unreachable!(),
        }
        let adapter = f.adapter_with_history(f.fake(Ok(evidence)));
        assert!(
            matches!(
                adapter.claim(f.landed.landed()),
                Err(PortError::Pending(reason))
                    if reason.category == "Invalid" && reason.subject == "claim history"
            ),
            "{field}"
        );
    }
}

/// `MembershipClaimHistory` over producer 1's frozen wire format, written by
/// hand: a member linked under an open head corroborates the receipt with
/// exactly the local binding (S2's R3-1: no other answer passes).
#[test]
fn membership_history_corroborates_a_linked_member() {
    let f = Fixture::new();
    let local = f
        .claim()
        .unwrap_or_else(|_| panic!("the local history corroborates"));
    f.link_member();
    let central = f
        .central()
        .claim(f.landed.landed())
        .unwrap_or_else(|_| panic!("the linked member corroborates"));
    assert_eq!(central, local);
}

/// `MembershipClaimHistory` over producer 1's real ledger (S2's R3-2): this
/// attempt, registered and with its claim request published as a start
/// publishes them, corroborates the receipt with exactly the local binding.
#[test]
fn membership_history_corroborates_a_registered_member() {
    let f = Fixture::new();
    let local = f
        .claim()
        .unwrap_or_else(|_| panic!("the local history corroborates"));
    let (_, request) = f.member();
    f.register(&f.receipt.attempt.nonce, f.context.clone())
        .request_claim(&request)
        .unwrap();
    let central = f
        .central()
        .claim(f.landed.landed())
        .unwrap_or_else(|_| panic!("the registered member corroborates"));
    assert_eq!(central, local);
}

/// The real ledger's other answers. Another attempt's member does not stand
/// in for this one (Missing); a member without its claim request is
/// Missing `claim request`; a member under another context is Invalid
/// `claim history`. Each is Pending.
#[test]
fn membership_history_pends_on_an_unlinked_unrequested_or_foreign_member() {
    let pending =
        |f: &Fixture, category: &str, subject: &str| match f.central().claim(f.landed.landed()) {
            Err(PortError::Pending(reason)) => {
                assert_eq!((&*reason.category, &*reason.subject), (category, subject));
            }
            _ => panic!("expected Pending({category} {subject})"),
        };
    let f = Fixture::new();
    f.register(&"34".repeat(16), f.context.clone());
    pending(&f, "Missing", "membership nonce");
    f.register(&f.receipt.attempt.nonce, f.context.clone());
    pending(&f, "Missing", "claim request");

    let f = Fixture::new();
    let mut context = f.context.clone();
    context
        .measurement
        .as_mut()
        .unwrap()
        .capacity_profile_digest = "e".repeat(64);
    let (_, request) = f.member();
    f.register(&f.receipt.attempt.nonce, context)
        .request_claim(&request)
        .unwrap();
    pending(&f, "Invalid", "claim history");
}

/// A nonce the ledger has not linked (an empty ledger here) is Pending
/// Missing, and the observation writes nothing.
#[test]
fn membership_history_is_pending_until_the_member_is_linked() {
    let f = Fixture::new();
    let names = f.memory.names();
    assert!(matches!(
        f.central().claim(f.landed.landed()),
        Err(PortError::Pending(reason)) if reason.category == "Missing"
    ));
    assert_eq!(f.memory.names(), names);
}

/// The central history under S-3: past E+1, the fence.
#[test]
fn membership_history_under_a_later_epoch_is_fenced() {
    let f = Fixture::new();
    f.transfer_past();
    assert!(matches!(
        f.central().claim(f.landed.landed()),
        Err(PortError::Refused(error)) if error.code == "writer_fenced"
    ));
}
