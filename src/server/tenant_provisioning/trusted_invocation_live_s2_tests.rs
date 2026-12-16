//! P5 (decision 41; `dd009-e7-scope.md`, section 17): S2's live readers
//! over one trusted invocation. The world is lane I's owner fixture
//! (`super::super::tests::World`) with S2's evidence in the invocation's
//! own pairs, each written by its product path where one exists:
//! - the authority pair, under the binding's authority prefix, holds the
//!   authority record and, once w0 claimed, the successor's member
//!   (`Membership::register`), its capacity record (`publish_capacity`),
//!   its claim request and its claim receipt;
//! - the evidence pair holds W7 at the compiled W1b's locator, and the
//!   candidate's retained capacity evidence (`World::retain`).

use axum::http::StatusCode;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::json;

use super::super::super::d9_readers::runtime::ImageReceipt;
use super::super::tests::{NOW, World, binding};
use super::*;
use crate::server::{
    authority::{HeadRef, Phase, Record, WriterProfile},
    cloud_backup::{Cond, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, ArtifactRef, Platform,
    },
    image_quarantine::{CapacitySample, Context, MeasurementProfile},
    writer_authority::image::{
        self, AttemptRecord, BaseRef, Receipt,
        capacity::{generator, running_binary_sha256},
        history::{self, CLAIM_REQUEST_SCHEMA, ClaimRequest, Provenance},
        membership::{CLAIM_CAPACITY_SCHEMA, ClaimCapacity, Expected, MemberDraft, Membership},
    },
};

const WRITER: &str = "9876543210fedcba9876543210fedcba";
const NONCE: &str = "0123456789abcdef0123456789abcdef";
const REVISION: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ETAG: &str = "\"0x8DCAFE\"";
/// The successor's claim-time sample, then its claim: both before the
/// invocation's trusted clock.
const SAMPLED: u64 = NOW - 1_000;
pub(in super::super) const CLAIMED: u64 = NOW - 500;
/// w0's claim after T: the epoch mode (b) resolves.
const CLAIMED_EPOCH: u64 = 2;
const PROFILE: &str = "s2-p5-capacity.1";
const BUDGET: u64 = 1 << 30;
const OVERHEAD: u64 = 2_097_152;
const RESERVE: u64 = 4096;
/// `2 * (11 + 7) + 13 + 64 MiB`: the generator's floor for the peak.
const PEAK: u64 = 67_108_913;
const AVAILABLE: u64 = 50 << 30;
/// An executable that is neither the binding's nor this process's.
pub(in super::super) const OTHER: &str =
    "b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7";
const MIB: usize = 1024 * 1024;

/// W7's image digest.
fn digest() -> String {
    format!("sha256:{}", "d1".repeat(32))
}

/// The binding's executable (`qualification::tests::candidate`).
pub(in super::super) fn bound() -> String {
    binding(|_| {}).binary_sha256
}

/// An approved record the generator accepts, with `budget`.
fn approved_record(budget: u64) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.s8-capacity-record/1",
        "measurement_profile_id": PROFILE,
        "budget_bytes": budget,
        "overhead_bytes": OVERHEAD,
        "free_reserve_bytes": RESERVE,
        "largest_spool_bytes": 1u64 << 20,
        "restore_envelope": {
            "max_database_bytes": 11, "max_bundle_bytes": 13,
            "max_replay_segment_bytes": 7, "max_restored_bytes": 23,
            "additional_peak_bytes": PEAK, "additional_peak_inodes": 19
        }
    }))
    .unwrap()
}

/// The probe's manifest line for an ext4 volume.
fn measurement() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.writer-image-measurement/1",
        "platform": {
            "os": "linux", "architecture": "x86_64", "filesystem": "ext4",
            "binary_sha256": bound()
        },
        "volume": {
            "measured": "root", "total_bytes": 100u64 << 30, "available_bytes": AVAILABLE,
            "total_inodes": 1_000_000u64, "available_inodes": 500_000u64
        }
    }))
    .unwrap()
}

fn head(epoch: u64) -> HeadRef {
    HeadRef {
        epoch,
        set_id: "20261205T000000Z-0123456789abcdef".into(),
        manifest_sha256: "c".repeat(64),
        index_sha256: None,
        sequence: 4,
        chain_sha256: "a".repeat(64),
    }
}

fn base() -> BaseRef {
    BaseRef {
        set_id: "20261205T000000Z-0123456789abcdef".into(),
        epoch: 1,
        sequence: 4,
        manifest_sha256: "c".repeat(64),
    }
}

/// A Linux x86_64 process whose executable hashes to `binary`.
fn linux(binary: String) -> impl Fn() -> Process {
    move || Process {
        os: "linux".into(),
        architecture: "x86_64".into(),
        binary_sha256: Some(binary.clone()),
    }
}

fn refused<T: std::fmt::Debug>(result: Result<T, ApiError>, needle: &str) {
    let error = result.expect_err(needle);
    assert_eq!(error.code, "qualification_missing", "{needle}");
    assert_eq!(error.status, StatusCode::CONFLICT, "{needle}");
    assert!(
        error.message.contains(needle),
        "{needle}: {}",
        error.message
    );
}

const PENDING: &str = "has no claim yet (pending)";

/// Lane I's owner fixture with S2's evidence (see the module
/// documentation).
pub(in super::super) struct S2 {
    world: World,
    /// The binding's authority prefix: the authority pair's.
    prefix: String,
    /// The approved record, and the capacity file it and the measurement
    /// generate.
    record: Vec<u8>,
    file: Vec<u8>,
    /// The candidate, whose capacity evidence is retained in the world.
    candidate: D9Candidate,
}

impl S2 {
    pub(in super::super) fn new() -> Self {
        let world = World::new();
        let record = approved_record(BUDGET);
        let file = generator::generate(&record, &measurement()).unwrap();
        let mut candidate = qualification::tests::candidate();
        candidate["capacity"] = json!({
            "file": world.retain(&file, "application/json"),
            "measurement": world.retain(&measurement(), "application/json"),
            "approved_record": world.retain(&record, "application/json"),
        });
        Self {
            world,
            prefix: binding(|_| {}).scope.authority.prefix,
            record,
            file,
            candidate: serde_json::from_value(candidate).unwrap(),
        }
    }

    /// An invocation over this world, at `work`'s call point.
    pub(in super::super) fn work(&self) -> TrustedInvocation {
        self.world.invoked(binding(|_| {})).unwrap()
    }

    /// An invocation at d9-accept's publication, offering `retained` as
    /// the candidate's capacity file.
    pub(in super::super) fn publication(&self, retained: &ArtifactRef) -> TrustedInvocation {
        self.work().at_publication(retained.clone())
    }

    /// The candidate's retained capacity file.
    pub(in super::super) fn retained(&self) -> ArtifactRef {
        self.candidate.capacity.file.clone()
    }

    fn put_authority(&self, name: &str, bytes: &[u8]) {
        self.world
            .authority
            .put(&format!("{}{name}", self.prefix), bytes, Cond::Create)
            .unwrap();
    }

    /// The authority record at `epoch`, claimed by [`WRITER`], transferred
    /// (`base`) or not.
    fn record(&self, epoch: u64, transferred: bool) {
        let record = Record {
            schema: "vlite.writer-authority/1".into(),
            installation_id: "0123456789abcdef".into(),
            scope_id: "scope".into(),
            lineage: "00000000000000aa".into(),
            writer_id: Some(WRITER.into()),
            epoch,
            revision: REVISION.into(),
            phase: Phase::Recovering,
            base: transferred.then(|| head(epoch - 1)),
            head: None,
            claimed_unix_ms: Some(CLAIMED),
            binding: None,
            writer_profile: Some(WriterProfile::DisposableV1),
            maintenance: None,
            planned: None,
        };
        record.validate().unwrap();
        self.put_authority("authority.json", &serde_json::to_vec(&record).unwrap());
    }

    /// Seed preflight: the record at epoch 1 with no base, and no S2
    /// attempt evidence at 1, so mode (a)'s guard holds.
    pub(in super::super) fn seeded(self) -> Self {
        self.record(1, false);
        self
    }

    /// w0's claim after T: the record at [`CLAIMED_EPOCH`], transferred and
    /// claimed by [`WRITER`]; its successor [`NONCE`], running `binary`,
    /// registered over this world's file, with its capacity record and
    /// claim request; and its claim receipt at `claimed_unix_ms`.
    pub(in super::super) fn claimed(self, binary: &str, claimed_unix_ms: u64) -> Self {
        let epoch = CLAIMED_EPOCH;
        self.record(epoch, true);
        let membership =
            Membership::open(self.world.authority.as_ref(), &self.prefix, epoch).unwrap();
        let measured = MeasurementProfile {
            measurement_profile_id: PROFILE.into(),
            capacity_profile_digest: sha_hex(&self.file),
        };
        let member = membership
            .register(MemberDraft {
                nonce: NONCE.into(),
                context: Context {
                    writer_profile: "disposable-v1".into(),
                    incarnation: "0123456789abcdef".into(),
                    scope: "scope".into(),
                    lineage: "00000000000000aa".into(),
                    store_prefix: self.prefix.clone(),
                    measurement: Some(measured.clone()),
                },
                volume: "f".repeat(32),
                provenance: Provenance {
                    process: history::Process::Linux {
                        pid: 4242,
                        start_ticks: 987_654,
                        boot_id: "6f1d2c3b-4a59-4e8f-9a7b-0c1d2e3f4a5b".into(),
                    },
                    replica: None,
                    binary_sha256: binary.into(),
                },
                expected: Expected {
                    revision: REVISION.into(),
                    etag: ETAG.into(),
                    base: base(),
                },
                registered_unix_ms: SAMPLED - 100,
            })
            .unwrap();
        membership
            .publish_capacity(&ClaimCapacity {
                schema: CLAIM_CAPACITY_SCHEMA.into(),
                epoch,
                nonce: NONCE.into(),
                volume: member.volume.clone(),
                capacity_file_sha256: sha_hex(&self.file),
                capacity_file: BASE64_STANDARD.encode(&self.file),
                sample: CapacitySample {
                    writer_profile: "disposable-v1".into(),
                    volume: member.volume.clone(),
                    used: 1 << 20,
                    reserved: 0,
                    overhead: OVERHEAD,
                    budget: BUDGET,
                    available_bytes: AVAILABLE,
                    available_inodes: 500_000,
                    reserved_inodes: 0,
                    free_reserve: RESERVE,
                    revision: 3,
                    measurement: Some(measured),
                },
                sampled_unix_ms: SAMPLED,
            })
            .unwrap();
        membership
            .request_claim(&ClaimRequest {
                schema: CLAIM_REQUEST_SCHEMA.into(),
                operation_id: format!("start-{NONCE}"),
                nonce: NONCE.into(),
                epoch,
                revision: REVISION.into(),
                etag: ETAG.into(),
                requested_unix_ms: SAMPLED + 50,
            })
            .unwrap();
        let receipt = Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: AttemptRecord {
                installation_id: "0123456789abcdef".into(),
                scope_id: "scope".into(),
                lineage: "00000000000000aa".into(),
                target: serde_json::from_value(json!({
                    "account": "vliteacct", "container": "vlite-data", "prefix": self.prefix
                }))
                .unwrap(),
                epoch,
                nonce: NONCE.into(),
                revision: REVISION.into(),
                etag: ETAG.into(),
                base: base(),
            },
            writer_id: WRITER.into(),
            claim_epoch: epoch,
            claim_revision: "d".repeat(32),
            claimed_unix_ms,
        };
        self.world
            .authority
            .put(
                &image::coordination_name(&self.prefix, epoch, image::CLAIM_FILE),
                &serde_json::to_vec(&receipt).unwrap(),
                Cond::Create,
            )
            .unwrap();
        self
    }

    /// W7, mapping [`digest`] to `binary`, for `run_id` and
    /// `candidate_commit`, retained at `name` in the evidence store.
    fn image_receipt_at(&self, name: &str, binary: &str, run_id: &str, candidate_commit: &str) {
        let receipt: ImageReceipt = serde_json::from_value(json!({
            "baselineSha256": "f3".repeat(32),
            "binary_run_id": "cb2",
            "binary_sha256": binary,
            "buildArgs": [],
            "buildRunId": "cb1",
            "builtAt": "2026-12-05T12:00:00.0000000+00:00",
            "candidateSha": candidate_commit,
            "digest": digest(),
            "dockerfile": "Dockerfile",
            "loginServer": "vhas85e7a1c0d9b2facr.azurecr.io",
            "phase1PlanSha256": "a1".repeat(32),
            "platform": "linux/amd64",
            "registryBodySha256": "e2".repeat(32),
            "registryId": "registry",
            "registryOperationId": "create-registry",
            "registryTags": {},
            "repository": "vlite-s8",
            "runId": run_id,
            "schema": "vlite.s8-image-receipt/3",
            "tag": candidate_commit,
            "target": "api",
        }))
        .unwrap();
        self.world
            .evidence
            .put(name, &serde_json::to_vec(&receipt).unwrap(), Cond::Create)
            .unwrap();
    }

    /// The evidence pair's name for W7: the compiled W1b's locator under
    /// the evidence prefix.
    fn image_receipt_name(&self) -> String {
        format!(
            "{}{}",
            self.work().evidence().scope.prefix,
            acceptor_policy().unwrap().locators.image_receipt
        )
    }

    /// W7 for this campaign, mapping its digest to `binary`, at its name.
    fn image_receipt(self, binary: &str) -> Self {
        let bound = binding(|_| {});
        self.image_receipt_at(
            &self.image_receipt_name(),
            binary,
            &bound.run_id,
            &bound.candidate_commit,
        );
        self
    }
}

/// G's `capacity_file()` in mode (a): at d9-accept's publication while S2's
/// guard holds, the capacity file is the one the invocation offers as the
/// candidate's retained file, read through G's `artifact()`: at its
/// retention revision, digest and length, within G's 1 MiB. At `work`'s
/// call point the same state is pending, and no retained file is read:
/// `work` has none, and refuses if asked.
#[test]
fn capacity_file_is_the_retained_file_only_at_publication_in_mode_a() {
    let s2 = S2::new().seeded();
    assert_eq!(
        capacity_file(&s2.publication(&s2.retained())).unwrap(),
        s2.file
    );
    let offered =
        generator::generate(&approved_record(BUDGET - (1 << 20)), &measurement()).unwrap();
    assert_ne!(offered, s2.file);
    let reference = s2.world.retain(&offered, "application/json");
    assert_eq!(
        capacity_file(&s2.publication(&reference)).unwrap(),
        offered,
        "the file the invocation offers"
    );

    let mut moved = s2.retained();
    moved.retention_revision = "\"0x8DD0000000000009\"".into();
    refused(
        capacity_file(&s2.publication(&moved)),
        "is not at its retention revision",
    );
    let large = s2.world.retain(&vec![b' '; MIB + 1], "application/json");
    refused(
        capacity_file(&s2.publication(&large)),
        "reference is not a bounded content address",
    );

    refused(capacity_file(&s2.work()), PENDING);
    refused(
        retained_file(&s2.work()),
        "work's call point has no retained capacity file",
    );
    assert_eq!(
        retained_file(&s2.publication(&s2.retained())).unwrap(),
        s2.file
    );
}

/// G's `capacity_file()` in mode (b): once w0 claimed, it is the claimed
/// member's capacity record's file, at `work` and at publication alike,
/// where the offered retained file is never read.
#[test]
fn capacity_file_in_mode_b_is_the_claimed_members_record() {
    let s2 = S2::new().claimed(&bound(), CLAIMED);
    assert_eq!(capacity_file(&s2.work()).unwrap(), s2.file);
    let mut unread = s2.retained();
    unread.retention_revision = "\"0x8DD0000000000009\"".into();
    assert_eq!(capacity_file(&s2.publication(&unread)).unwrap(), s2.file);
}

/// G's `runtime()` hashes this process: W7 must map its digest to the
/// running executable, and the process must run on W7's linux/amd64.
#[test]
fn runtime_observes_the_running_executable() {
    let running = running_binary_sha256().expect("the test binary hashes");
    let s2 = S2::new().seeded().image_receipt(&running);
    let observed = runtime(&s2.publication(&s2.retained()));
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert_eq!(
            observed.unwrap(),
            Runtime {
                image_digest: digest(),
                binary_sha256: running,
                platform: Platform {
                    os: "linux".into(),
                    architecture: "x86_64".into(),
                    filesystem: "ext4".into(),
                },
            }
        );
    } else {
        refused(
            observed,
            "running process is not on the image receipt's linux/amd64 platform",
        );
    }
    let s2 = S2::new().seeded().image_receipt(OTHER);
    refused(
        runtime(&s2.publication(&s2.retained())),
        "maps its digest to another executable than the running one",
    );
}

/// G's `runtime()` reads W7 at the compiled W1b's locator under the
/// evidence prefix, bound to the binding's run and candidate, and observes
/// the successor at the invocation's call point: in mode (a) the image
/// digest is W7's and the filesystem the retained file's.
#[test]
fn runtime_reads_w7_at_its_locator_for_the_binding() {
    let process = linux(bound());
    let s2 = S2::new().seeded().image_receipt(&bound());
    let expected = Runtime {
        image_digest: digest(),
        binary_sha256: bound(),
        platform: Platform {
            os: "linux".into(),
            architecture: "x86_64".into(),
            filesystem: "ext4".into(),
        },
    };
    assert_eq!(
        runtime_of(&s2.publication(&s2.retained()), &process).unwrap(),
        expected
    );
    refused(runtime_of(&s2.work(), &process), PENDING);

    const NOT_RETAINED: &str = "image receipt (W7) is not retained";
    let s2 = S2::new().seeded();
    refused(
        runtime_of(&s2.publication(&s2.retained()), &process),
        NOT_RETAINED,
    );
    let bound_binding = binding(|_| {});
    let locator = acceptor_policy().unwrap().locators.image_receipt;
    s2.image_receipt_at(
        &locator,
        &bound(),
        &bound_binding.run_id,
        &bound_binding.candidate_commit,
    );
    refused(
        runtime_of(&s2.publication(&s2.retained()), &process),
        NOT_RETAINED,
    );

    const ANOTHER: &str = "image receipt (W7) is another campaign's or another candidate's";
    let other_commit = "c".repeat(40);
    for (run_id, candidate_commit) in [
        ("0123456789ac", bound_binding.candidate_commit.as_str()),
        (bound_binding.run_id.as_str(), other_commit.as_str()),
    ] {
        let s2 = S2::new().seeded();
        s2.image_receipt_at(&s2.image_receipt_name(), &bound(), run_id, candidate_commit);
        refused(
            runtime_of(&s2.publication(&s2.retained()), &process),
            ANOTHER,
        );
    }
}

/// G's `runtime()` in mode (b): the running executable must also be the
/// claimed member's, and the filesystem is its capacity record's file's.
/// At publication the offered retained file is never read.
#[test]
fn runtime_in_mode_b_is_the_claimed_members_executable() {
    let process = linux(bound());
    let s2 = S2::new().claimed(&bound(), CLAIMED).image_receipt(&bound());
    let observed = runtime_of(&s2.work(), &process).unwrap();
    assert_eq!(
        (
            observed.binary_sha256.as_str(),
            observed.platform.filesystem.as_str()
        ),
        (bound().as_str(), "ext4")
    );
    let mut unread = s2.retained();
    unread.retention_revision = "\"0x8DD0000000000009\"".into();
    assert_eq!(
        runtime_of(&s2.publication(&unread), &process).unwrap(),
        observed
    );

    let s2 = S2::new().claimed(OTHER, CLAIMED).image_receipt(&bound());
    refused(
        runtime_of(&s2.work(), &process),
        "running executable is not the claimed successor's executable",
    );
}

/// G's `verify_capacity()` in mode (a): the candidate's retained
/// measurement and approved record, read through G's `artifact()`, must
/// regenerate the admitted file, and the approved record must be listed.
/// The production reader follows the compiled W1b's membership: it admits
/// the record if W1b lists it, and refuses it if not. Whether W1b is a
/// draft doesn't decide it; the draft lists only a placeholder record.
#[test]
fn verify_capacity_reads_the_retained_evidence_under_the_compiled_w1b() {
    let s2 = S2::new().seeded();
    let invocation = s2.publication(&s2.retained());
    let file = CapacityFile::parse(&s2.file).unwrap();
    let listed = [sha_hex(&s2.record)];
    verify_listed(&invocation, &s2.candidate, &file, &listed).unwrap();
    let compiled = acceptor_policy()
        .unwrap()
        .capacity
        .approved_records
        .contains(&listed[0]);
    let verified = verify_capacity(&invocation, &s2.candidate, &file);
    if compiled {
        verified.unwrap();
    } else {
        refused(
            verified,
            "the approved record is not listed in the committed acceptor policy",
        );
    }

    let mut moved = s2.candidate.clone();
    moved.capacity.measurement.retention_revision = "\"0x8DD0000000000009\"".into();
    refused(
        verify_listed(&invocation, &moved, &file, &listed),
        "is not at its retention revision",
    );
    let other = approved_record(BUDGET - (1 << 20));
    let mut another = s2.candidate.clone();
    another.capacity.approved_record = s2.world.retain(&other, "application/json");
    refused(
        verify_listed(&invocation, &another, &file, &[sha_hex(&other)]),
        "is not the one its approved record and measurement generate",
    );
    refused(
        verify_listed(&s2.work(), &s2.candidate, &file, &listed),
        PENDING,
    );
}

/// G's `verify_capacity()` in mode (b): the claimed member's capacity
/// record must be the file's, and its claim no later than the invocation's
/// trusted clock.
#[test]
fn verify_capacity_in_mode_b_checks_the_claim_against_the_trusted_clock() {
    let file = |s2: &S2| CapacityFile::parse(&s2.file).unwrap();
    let s2 = S2::new().claimed(&bound(), CLAIMED);
    let listed = [sha_hex(&s2.record)];
    verify_listed(&s2.work(), &s2.candidate, &file(&s2), &listed).unwrap();
    let s2 = S2::new().claimed(&bound(), NOW + 1);
    refused(
        verify_listed(&s2.work(), &s2.candidate, &file(&s2), &listed),
        "its claim is in the future",
    );
}

/// `s2-c`'s live fact (decision 41 section 1.6): in mode (b) the claimed
/// member is a disposable-v1 writer of the admitted file running the
/// binding's executable. Mode (a) has no successor, so no live fact.
#[test]
fn s2c_live_fact_is_the_claimed_member_running_the_bindings_executable() {
    let s2 = S2::new().claimed(&bound(), CLAIMED);
    s2c_live_fact(&s2.work()).unwrap();
    let s2 = S2::new().claimed(OTHER, CLAIMED);
    refused(
        s2c_live_fact(&s2.work()),
        "s2-c: the claimed successor is not a disposable-v1 writer of the admitted file and the binding's binary",
    );
    let s2 = S2::new().seeded();
    s2c_live_fact(&s2.publication(&s2.retained())).unwrap();
    refused(s2c_live_fact(&s2.work()), PENDING);
}
