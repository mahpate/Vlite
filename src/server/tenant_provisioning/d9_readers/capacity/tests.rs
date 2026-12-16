//! Decision 41 section 1.2 (P2): the successor both modes resolve, and
//! `verify_capacity()` and `s2-c`'s live fact over it.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::server::{
    authority::{HeadRef, Phase, Record, WriterProfile},
    cloud_backup::fake::{Fault, Memory, Op},
    image_quarantine::{Context, MeasurementProfile},
    writer_authority::image::{
        AttemptRecord, BaseRef, Receipt,
        history::{CLAIM_REQUEST_SCHEMA, ClaimRequest, Process, Provenance},
        membership::{CLAIM_CAPACITY_SCHEMA, Expected, MemberDraft},
    },
};

const PREFIX: &str = "vlite/prod/";
const NONCE: &str = "0123456789abcdef0123456789abcdef";
const WRITER: &str = "9876543210fedcba9876543210fedcba";
const REVISION: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const ETAG: &str = "\"0x8DCAFE\"";
const CLAIMED: u64 = 1_764_720_000_500;
const SAMPLED: u64 = 1_764_720_000_400;
const NOW: u64 = 1_764_720_001_000;
const PROFILE: &str = "s2-d9-capacity.1";
const BINARY: &str = "e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7";
const BUDGET: u64 = 1 << 30;
const OVERHEAD: u64 = 2_097_152;
const RESERVE: u64 = 4096;
/// `2 * (11 + 7) + 13 + 64 MiB`: the generator's floor for the peak.
const PEAK: u64 = 67_108_913;
const AVAILABLE: u64 = 50 << 30;

/// An approved record the generator accepts, with `budget` and `reserve`.
fn record_bytes(budget: u64, reserve: u64) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.s8-capacity-record/1",
        "measurement_profile_id": PROFILE,
        "budget_bytes": budget,
        "overhead_bytes": OVERHEAD,
        "free_reserve_bytes": reserve,
        "largest_spool_bytes": 1u64 << 20,
        "restore_envelope": {
            "max_database_bytes": 11, "max_bundle_bytes": 13,
            "max_replay_segment_bytes": 7, "max_restored_bytes": 23,
            "additional_peak_bytes": PEAK, "additional_peak_inodes": 19
        }
    }))
    .unwrap()
}

/// The probe's one manifest line for a volume with `available` bytes and
/// `inodes` inodes free.
fn measurement(available: u64, inodes: u64) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.writer-image-measurement/1",
        "platform": {
            "os": "linux", "architecture": "x86_64", "filesystem": "ext4",
            "binary_sha256": BINARY
        },
        "volume": {
            "measured": "root", "total_bytes": 100u64 << 30, "available_bytes": available,
            "total_inodes": 1_000_000u64, "available_inodes": inodes
        }
    }))
    .unwrap()
}

/// What the harness approved and measured, and the file they generate.
struct Inputs {
    record: Vec<u8>,
    measurement: Vec<u8>,
    file: Vec<u8>,
    approved: Vec<String>,
}

fn inputs(budget: u64, reserve: u64, available: u64, inodes: u64) -> Inputs {
    let record = record_bytes(budget, reserve);
    let measurement = measurement(available, inodes);
    let file = generator::generate(&record, &measurement).unwrap();
    Inputs {
        approved: vec!["0".repeat(64), sha_hex(&record)],
        record,
        measurement,
        file,
    }
}

fn approved() -> Inputs {
    inputs(BUDGET, RESERVE, AVAILABLE, 500_000)
}

fn approval(inputs: &Inputs) -> Approval<'_> {
    Approval {
        measurement: &inputs.measurement,
        approved_record: &inputs.record,
        approved_records: &inputs.approved,
        now_unix_ms: NOW,
    }
}

fn head(epoch: u64) -> HeadRef {
    HeadRef {
        epoch,
        set_id: "20261202T000000Z-0123456789abcdef".into(),
        manifest_sha256: "c".repeat(64),
        index_sha256: None,
        sequence: 4,
        chain_sha256: "a".repeat(64),
    }
}

fn base() -> BaseRef {
    BaseRef {
        set_id: "20261202T000000Z-0123456789abcdef".into(),
        epoch: 1,
        sequence: 4,
        manifest_sha256: "c".repeat(64),
    }
}

/// The authority record at `epoch`, transferred (`base`) or not, and
/// claimed by `writer` or not.
fn authority(memory: &Memory, epoch: u64, transferred: bool, writer: Option<&str>) {
    let record = Record {
        schema: "vlite.writer-authority/1".into(),
        installation_id: "0123456789abcdef".into(),
        scope_id: "scope".into(),
        lineage: "00000000000000aa".into(),
        writer_id: writer.map(str::to_owned),
        epoch,
        revision: REVISION.into(),
        phase: Phase::Recovering,
        base: transferred.then(|| head(epoch - 1)),
        head: None,
        claimed_unix_ms: writer.map(|_| CLAIMED),
        binding: None,
        writer_profile: Some(WriterProfile::DisposableV1),
        maintenance: None,
        planned: None,
    };
    record.validate().unwrap();
    memory.set_raw(
        &format!("{PREFIX}authority.json"),
        &serde_json::to_vec(&record).unwrap(),
    );
}

/// A start of `epoch` registered as member `NONCE` over `file`, its claim
/// request and capacity record published, and its claim receipt.
fn successor_objects(memory: &Memory, epoch: u64, file: &[u8]) {
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    let membership = Membership::open(memory, PREFIX, epoch).unwrap();
    let measurement = MeasurementProfile {
        measurement_profile_id: PROFILE.into(),
        capacity_profile_digest: sha_hex(file),
    };
    let member = membership
        .register(MemberDraft {
            nonce: NONCE.into(),
            context: Context {
                writer_profile: "disposable-v1".into(),
                incarnation: "0123456789abcdef".into(),
                scope: "scope".into(),
                lineage: "00000000000000aa".into(),
                store_prefix: PREFIX.into(),
                measurement: Some(measurement.clone()),
            },
            volume: "f".repeat(32),
            provenance: Provenance {
                process: Process::Linux {
                    pid: 4242,
                    start_ticks: 987_654,
                    boot_id: "6f1d2c3b-4a59-4e8f-9a7b-0c1d2e3f4a5b".into(),
                },
                replica: None,
                binary_sha256: BINARY.into(),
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
            capacity_file_sha256: sha_hex(file),
            capacity_file: BASE64_STANDARD.encode(file),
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
                measurement: Some(measurement),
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
    memory.set_raw(
        &image::coordination_name(PREFIX, epoch, image::CLAIM_FILE),
        &serde_json::to_vec(&receipt(epoch, NONCE, WRITER)).unwrap(),
    );
}

fn receipt(epoch: u64, nonce: &str, writer: &str) -> Receipt {
    Receipt {
        schema: "vlite.writer-image-receipt/1".into(),
        attempt: AttemptRecord {
            installation_id: "0123456789abcdef".into(),
            scope_id: "scope".into(),
            lineage: "00000000000000aa".into(),
            target: serde_json::from_value(json!({
                "account": "vliteacct", "container": "vlite-data", "prefix": PREFIX
            }))
            .unwrap(),
            epoch,
            nonce: nonce.into(),
            revision: REVISION.into(),
            etag: ETAG.into(),
            base: base(),
        },
        writer_id: writer.into(),
        claim_epoch: epoch,
        claim_revision: "d".repeat(32),
        claimed_unix_ms: CLAIMED,
    }
}

fn store(memory: &Arc<Memory>) -> Arc<dyn ObjectStore> {
    memory.clone()
}

fn no_retained() -> Result<Vec<u8>, ApiError> {
    panic!("mode (b) never reads the candidate's retained file")
}

fn resolve(memory: &Arc<Memory>, point: CallPoint) -> Result<Successor, ApiError> {
    successor(store(memory), PREFIX, point, &no_retained)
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

/// A claimed successor at epoch 2 over [`approved`]'s file, resolved from
/// its store (the runtime tests' fixture).
pub(in crate::server::tenant_provisioning::d9_readers) fn claimed_successor() -> Successor {
    let memory = Arc::new(Memory::default());
    authority(&memory, 2, true, Some(WRITER));
    successor_objects(&memory, 2, &approved().file);
    resolve(&memory, CallPoint::Work).unwrap()
}

/// Mode (a) holds only at publication, while the record has no base and E
/// has neither a claim receipt nor a membership head: the candidate's
/// retained file is read then, and only then.
#[test]
fn seed_preflight_is_mode_a_only_while_s2s_guard_holds() {
    let file = approved().file;
    let memory = Arc::new(Memory::default());
    authority(&memory, 1, false, Some(WRITER));
    let reads = std::cell::Cell::new(0);
    let retained = || {
        reads.set(reads.get() + 1);
        Ok(file.clone())
    };
    assert_eq!(
        successor(store(&memory), PREFIX, CallPoint::Publication, &retained).unwrap(),
        Successor::Seed {
            epoch: 1,
            file: file.clone()
        }
    );
    assert_eq!(reads.get(), 1);
    assert_eq!(
        capacity_bytes(store(&memory), PREFIX, CallPoint::Publication, &retained).unwrap(),
        file
    );
    assert_eq!(reads.get(), 2);
    // `work` is mode (b) whatever the guard: pending before any claim.
    refused(
        successor(store(&memory), PREFIX, CallPoint::Work, &retained),
        "has no claim yet (pending)",
    );
    // A transferred record, a membership head or a claim receipt each
    // leaves mode (a).
    let transferred = Arc::new(Memory::default());
    authority(&transferred, 2, true, None);
    refused(
        successor(
            store(&transferred),
            PREFIX,
            CallPoint::Publication,
            &retained,
        ),
        "writer epoch 2 has no claim yet (pending)",
    );
    let registered = Arc::new(Memory::default());
    authority(&registered, 1, false, Some(WRITER));
    registered.set_raw(
        &Membership::open(registered.as_ref(), PREFIX, 1)
            .unwrap()
            .head_name(),
        b"{}",
    );
    refused(
        successor(
            store(&registered),
            PREFIX,
            CallPoint::Publication,
            &retained,
        ),
        "has no claim yet (pending)",
    );
    let claimed = Arc::new(Memory::default());
    authority(&claimed, 1, false, Some(WRITER));
    claimed.set_raw(
        &image::coordination_name(PREFIX, 1, image::CLAIM_FILE),
        b"{}",
    );
    refused(
        successor(store(&claimed), PREFIX, CallPoint::Publication, &retained),
        "claim receipt is not one",
    );
    assert_eq!(reads.get(), 2, "mode (b) never reads the retained file");
    // A retained file that cannot be read refuses mode (a).
    refused(
        successor(store(&memory), PREFIX, CallPoint::Publication, &|| {
            Err(missing("retained artifact unreadable"))
        }),
        "retained artifact unreadable",
    );
}

/// Unreadable S2 evidence refuses in either mode, never falling back.
#[test]
fn an_unreadable_record_receipt_or_head_refuses() {
    let file = approved().file;
    let retained = || Ok(file.clone());
    let missing_record = Arc::new(Memory::default());
    refused(
        successor(
            store(&missing_record),
            PREFIX,
            CallPoint::Publication,
            &retained,
        ),
        "authority record could not be read (writer_authority_missing)",
    );
    for (name, what) in [
        (
            image::coordination_name(PREFIX, 1, image::CLAIM_FILE),
            "claim receipt could not be read",
        ),
        (
            Membership::open(&Memory::default(), PREFIX, 1)
                .unwrap()
                .head_name(),
            "membership head could not be read",
        ),
    ] {
        let memory = Arc::new(Memory::default());
        authority(&memory, 1, false, Some(WRITER));
        memory.fault(Op::Get, &name, Fault::Refuse, 0, usize::MAX);
        refused(
            successor(store(&memory), PREFIX, CallPoint::Publication, &retained),
            what,
        );
    }
}

/// Mode (b): the record's E and writer, E's claim receipt, its nonce and
/// that member, with its claim request and verified capacity record.
#[test]
fn a_claimed_successor_is_resolved_from_its_claim_never_the_latest_member() {
    let file = approved().file;
    let memory = Arc::new(Memory::default());
    authority(&memory, 2, true, Some(WRITER));
    successor_objects(&memory, 2, &file);
    // A later member of the same epoch is never chosen.
    let membership = Membership::open(memory.as_ref(), PREFIX, 2).unwrap();
    let mut later = membership.lookup(NONCE).unwrap().0;
    later.nonce = "1".repeat(32);
    let draft = MemberDraft {
        nonce: later.nonce.clone(),
        context: later.context.clone(),
        volume: "e".repeat(32),
        provenance: Provenance {
            process: later.process.clone(),
            replica: None,
            binary_sha256: "d".repeat(64),
        },
        expected: later.expected.clone(),
        registered_unix_ms: NOW,
    };
    membership.register(draft).unwrap();
    for point in [CallPoint::Publication, CallPoint::Work] {
        let Successor::Claimed(claimed) = resolve(&memory, point).unwrap() else {
            panic!("mode (b)")
        };
        assert_eq!(claimed.epoch, 2);
        assert_eq!(claimed.member.nonce, NONCE);
        assert_eq!(claimed.member.binary_sha256, BINARY);
        assert_eq!(claimed.file, file);
        assert_eq!(claimed.record.sampled_unix_ms, SAMPLED);
        assert_eq!(claimed.claimed_unix_ms, CLAIMED);
        assert_eq!(Successor::Claimed(claimed.clone()).file(), file.as_slice());
        assert_eq!(
            capacity_bytes(store(&memory), PREFIX, point, &no_retained).unwrap(),
            file
        );
    }
}

/// Mode (b) refuses a claim that names another writer or epoch, a nonce
/// that is no member, a member without its claim request or with another
/// observation, and a member without a verified capacity record.
#[test]
fn a_claim_that_does_not_resolve_one_successor_exactly_is_refused() {
    let file = approved().file;
    let setup = || {
        let memory = Arc::new(Memory::default());
        authority(&memory, 2, true, Some(WRITER));
        successor_objects(&memory, 2, &file);
        memory
    };
    let claim_name = image::coordination_name(PREFIX, 2, image::CLAIM_FILE);
    fn membership(memory: &Memory) -> Membership<'_> {
        Membership::open(memory, PREFIX, 2).unwrap()
    }
    // Another writer holds the record.
    let memory = setup();
    authority(&memory, 2, true, Some(&"5".repeat(32)));
    refused(
        resolve(&memory, CallPoint::Work),
        "does not name the authority record's writer",
    );
    // The record is unclaimed again (a later transfer cleared the writer).
    let memory = setup();
    authority(&memory, 2, true, None);
    refused(
        resolve(&memory, CallPoint::Work),
        "does not name the authority record's writer",
    );
    // The receipt is another epoch's.
    let memory = setup();
    let mut other = receipt(3, NONCE, WRITER);
    other.attempt.base.epoch = 2;
    memory.set_raw(&claim_name, &serde_json::to_vec(&other).unwrap());
    refused(
        resolve(&memory, CallPoint::Work),
        "does not name the authority record's writer",
    );
    // The receipt names a nonce that is no member.
    let memory = setup();
    memory.set_raw(
        &claim_name,
        &serde_json::to_vec(&receipt(2, &"2".repeat(32), WRITER)).unwrap(),
    );
    refused(resolve(&memory, CallPoint::Work), "no member claimed");
    // The member's claim request is gone.
    let memory = setup();
    memory
        .delete(&membership(&memory).claim_name(NONCE))
        .unwrap();
    refused(
        resolve(&memory, CallPoint::Work),
        "request or observation is not the claim's",
    );
    // The receipt's observation is not the member's.
    for edit in [
        (|r: &mut Receipt| r.attempt.revision = "c".repeat(32)) as fn(&mut Receipt),
        |r| r.attempt.etag = "\"0x8DBEEF\"".into(),
        |r| r.attempt.base.sequence = 5,
    ] {
        let memory = setup();
        let mut edited = receipt(2, NONCE, WRITER);
        edit(&mut edited);
        memory.set_raw(&claim_name, &serde_json::to_vec(&edited).unwrap());
        refused(
            resolve(&memory, CallPoint::Work),
            "request or observation is not the claim's",
        );
    }
    // No capacity record, or one that no longer verifies.
    let memory = setup();
    memory
        .delete(&membership(&memory).capacity_name(NONCE))
        .unwrap();
    refused(
        resolve(&memory, CallPoint::Work),
        "published no capacity record",
    );
    let memory = setup();
    memory.set_raw(&membership(&memory).capacity_name(NONCE), b"{}");
    refused(
        resolve(&memory, CallPoint::Work),
        "capacity record does not verify",
    );
}

/// Mode (a): listed approval, the generator's exact output, and a fresh
/// volume of the measured size that admits the restore's peak; every
/// refusal names its check.
#[test]
fn mode_a_verifies_the_approved_record_the_generator_and_the_measured_volume() {
    let approved_inputs = approved();
    let seed = Successor::Seed {
        epoch: 1,
        file: approved_inputs.file.clone(),
    };
    let file = CapacityFile::parse(&approved_inputs.file).unwrap();
    verify_capacity(&seed, &file, &approval(&approved_inputs)).unwrap();
    // Not listed in W1b.
    let mut unlisted = approved();
    unlisted
        .approved
        .retain(|digest| *digest != sha_hex(&unlisted.record));
    refused(
        verify_capacity(&seed, &file, &approval(&unlisted)),
        "not listed in the committed acceptor policy",
    );
    // The generator refuses its inputs (a measurement on another platform).
    let mut foreign = approved();
    foreign.measurement = String::from_utf8(foreign.measurement)
        .unwrap()
        .replace("x86_64", "aarch64")
        .into_bytes();
    refused(
        verify_capacity(&seed, &file, &approval(&foreign)),
        "do not generate a capacity file",
    );
    // The admitted bytes are not what the approved record and measurement
    // generate (another approved budget).
    let other = inputs_with_budget(BUDGET - 1);
    refused(
        verify_capacity(&seed, &file, &approval(&other)),
        "not the one its approved record and measurement generate",
    );
    // The parsed file is not the admitted one.
    let parsed = CapacityFile::parse(&other.file).unwrap();
    refused(
        verify_capacity(&seed, &parsed, &approval(&approved_inputs)),
        "parsed file is not the admitted one",
    );
    // A measured volume too small for the restore's peak and the reserve,
    // with too few inodes, or a budget below the peak and the overhead.
    for (budget, reserve, available, inodes) in [
        (BUDGET, RESERVE, PEAK + RESERVE - 1, 500_000),
        (BUDGET, RESERVE, PEAK + RESERVE, 18),
        (PEAK + OVERHEAD - 1, RESERVE, AVAILABLE, 500_000),
    ] {
        let tight = inputs(budget, reserve, available, inodes);
        let seed = Successor::Seed {
            epoch: 1,
            file: tight.file.clone(),
        };
        refused(
            verify_capacity(
                &seed,
                &CapacityFile::parse(&tight.file).unwrap(),
                &approval(&tight),
            ),
            "cannot admit the restore's peak (attributed, not observed)",
        );
    }
    // Equality admits.
    for (budget, reserve, available, inodes) in [
        (BUDGET, RESERVE, PEAK + RESERVE, 19),
        (PEAK + OVERHEAD, RESERVE, AVAILABLE, 500_000),
    ] {
        let exact = inputs(budget, reserve, available, inodes);
        let seed = Successor::Seed {
            epoch: 1,
            file: exact.file.clone(),
        };
        verify_capacity(
            &seed,
            &CapacityFile::parse(&exact.file).unwrap(),
            &approval(&exact),
        )
        .unwrap();
    }
}

fn inputs_with_budget(budget: u64) -> Inputs {
    inputs(budget, RESERVE, AVAILABLE, 500_000)
}

/// Mode (b) adds the successor's record: the admitted file's, its
/// claim-time sample admitting its volume at a zero peak, and sampled no
/// later than the claim, which is no later than now.
#[test]
fn mode_b_also_verifies_the_successors_claim_time_sample() {
    let inputs = approved();
    let file = CapacityFile::parse(&inputs.file).unwrap();
    let successor = claimed_successor();
    verify_capacity(&successor, &file, &approval(&inputs)).unwrap();
    let edited = |edit: &dyn Fn(&mut Claimed)| {
        let Successor::Claimed(mut claimed) = claimed_successor() else {
            unreachable!("a claimed successor")
        };
        edit(&mut claimed);
        Successor::Claimed(claimed)
    };
    for (case, successor, needle) in [
        (
            "digest",
            edited(&|c| c.record.capacity_file_sha256 = "0".repeat(64)),
            "not the admitted file's",
        ),
        (
            "epoch",
            edited(&|c| c.record.epoch = 3),
            "not the admitted file's",
        ),
        (
            "nonce",
            edited(&|c| c.record.nonce = "1".repeat(32)),
            "not the admitted file's",
        ),
        (
            "over budget",
            edited(&|c| c.record.sample.used = BUDGET - OVERHEAD + 1),
            "claim-time sample does not admit",
        ),
        (
            "over the free reserve",
            edited(&|c| c.record.sample.available_bytes = RESERVE - 1),
            "claim-time sample does not admit",
        ),
        (
            "reserved inodes",
            edited(&|c| {
                c.record.sample.reserved_inodes = 2;
                c.record.sample.available_inodes = 1;
            }),
            "claim-time sample does not admit",
        ),
        (
            "sampled after the claim",
            edited(&|c| c.record.sampled_unix_ms = CLAIMED + 1),
            "not before its claim",
        ),
        (
            "claimed in the future",
            edited(&|c| c.claimed_unix_ms = NOW + 1),
            "not before its claim",
        ),
    ] {
        let error = verify_capacity(&successor, &file, &approval(&inputs)).expect_err(case);
        assert_eq!(error.code, "qualification_missing", "{case}");
        assert!(error.message.contains(needle), "{case}: {}", error.message);
    }
    // Equality admits: the sample exactly at the budget and the reserve,
    // sampled at the claim, which is now.
    let exact = edited(&|c| {
        c.record.sample.used = BUDGET - OVERHEAD;
        c.record.sample.available_bytes = RESERVE;
        c.record.sampled_unix_ms = NOW;
        c.claimed_unix_ms = NOW;
    });
    verify_capacity(&exact, &file, &approval(&inputs)).unwrap();
}

/// Decision 41 section 1.6: mode (b)'s live fact for `s2-c`.
#[test]
fn s2c_live_fact_names_the_claimed_disposable_writer_of_the_admitted_file() {
    let seed = Successor::Seed {
        epoch: 1,
        file: approved().file,
    };
    s2c_live_fact(&seed, "0".repeat(64).as_str()).unwrap();
    let successor = claimed_successor();
    s2c_live_fact(&successor, BINARY).unwrap();
    refused(s2c_live_fact(&successor, &"0".repeat(64)), "s2-c");
    for edit in [
        (|c: &mut Claimed| c.member.context.writer_profile = "legacy".into()) as fn(&mut Claimed),
        |c| c.member.context.measurement = None,
        |c| c.file.push(b' '),
    ] {
        let Successor::Claimed(mut claimed) = claimed_successor() else {
            unreachable!("a claimed successor")
        };
        edit(&mut claimed);
        refused(s2c_live_fact(&Successor::Claimed(claimed), BINARY), "s2-c");
    }
}
