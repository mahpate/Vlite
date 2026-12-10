//! Decision 41 section 1.1 (P2): W7's golden vector from the CI child's
//! producer, its refusals, and `runtime()` over it.

use super::*;
use crate::server::{
    cloud_backup::{
        Blob, Cond,
        fake::{Fault, Memory, Op},
        sha_hex,
    },
    tenant_provisioning::d9_readers::capacity::Claimed,
    writer_authority::image::capacity::running_binary_sha256,
};

/// The CI child's W7 golden vector (decision 41, W7): 1183 bytes, the
/// restricted JCS profile, no BOM, no LF. Its producer pins these bytes.
const GOLDEN: &[u8] = br#"{"baselineSha256":"f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3","binary_run_id":"cb2","binary_sha256":"b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7b7","buildArgs":[],"buildRunId":"cb1","builtAt":"2026-12-04T12:00:00.0000000+00:00","candidateSha":"c4f1d00dc4f1d00dc4f1d00dc4f1d00dc4f1d00d","digest":"sha256:d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1","dockerfile":"Dockerfile","loginServer":"vhas85e7a1c0d9b2facr.azurecr.io","phase1PlanSha256":"a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1","platform":"linux/amd64","registryBodySha256":"e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2e2","registryId":"/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.ContainerRegistry/registries/vhas85e7a1c0d9b2facr","registryOperationId":"create-registry","registryTags":{"vliteMeasurement":"5e7a1c0d9b2f","vliteMeasurementExpires":"2026-12-05T12:00:00Z","vliteMeasurementOwner":"ha-harness"},"repository":"vlite-s8","runId":"5e7a1c0d9b2f","schema":"vlite.s8-image-receipt/3","tag":"c4f1d00dc4f1d00dc4f1d00dc4f1d00dc4f1d00d","target":"api"}"#;
const GOLDEN_SHA256: &str = "c334a61f7621d7fc5adfe685a678628de291f48ee89a1f15258762a26e1c050e";
const RUN: &str = "5e7a1c0d9b2f";
const CANDIDATE: &str = "c4f1d00dc4f1d00dc4f1d00dc4f1d00dc4f1d00d";

fn digest() -> String {
    format!("sha256:{}", "d1".repeat(32))
}

fn binary() -> String {
    "b7".repeat(32)
}

/// A capacity file w0 could admit, on `filesystem`, for `binary`.
fn capacity_file(filesystem: &str, binary: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "schema": "vlite.writer-image-capacity/1",
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "s2-d9-runtime.1",
        "measurement_sha256": "d".repeat(64),
        "platform": {
            "os": "linux", "architecture": "x86_64", "filesystem": filesystem,
            "binary_sha256": binary
        },
        "budget_bytes": 1_000_000_000u64,
        "overhead_bytes": 2_097_152u64,
        "free_reserve_bytes": 1024u64,
        "restore_envelope": {
            "max_database_bytes": 11, "max_bundle_bytes": 13,
            "max_replay_segment_bytes": 7, "max_restored_bytes": 23,
            "additional_peak_bytes": 67_108_913u64, "additional_peak_inodes": 19
        }
    }))
    .unwrap()
}

fn seed() -> Successor {
    Successor::Seed {
        epoch: 1,
        file: capacity_file("ext4", &binary()),
    }
}

/// A claimed successor whose member ran `member_binary`, admitted on
/// `filesystem`. Only the fields `runtime()` reads are meaningful.
fn claimed(filesystem: &str, member_binary: &str) -> Successor {
    let Successor::Claimed(claimed) = super::super::capacity::tests::claimed_successor() else {
        unreachable!("the fixture is a claimed successor")
    };
    let mut claimed: Claimed = *claimed;
    claimed.member.binary_sha256 = member_binary.into();
    claimed.file = capacity_file(filesystem, member_binary);
    Successor::Claimed(Box::new(claimed))
}

fn process() -> Process {
    Process {
        os: "linux".into(),
        architecture: "x86_64".into(),
        binary_sha256: Some(binary()),
    }
}

/// `edit` applied to the golden receipt's JSON, re-encoded compactly in the
/// same member order.
fn edited(edit: impl FnOnce(&mut serde_json::Map<String, serde_json::Value>)) -> Vec<u8> {
    let mut value: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(GOLDEN).unwrap();
    edit(&mut value);
    serde_json::to_vec(&value).unwrap()
}

fn refused(result: Result<impl std::fmt::Debug, ApiError>, needle: &str) {
    let error = result.expect_err(needle);
    assert_eq!(error.code, "qualification_missing", "{needle}");
    assert_eq!(error.status, axum::http::StatusCode::CONFLICT, "{needle}");
    assert!(
        error.message.contains(needle),
        "{needle}: {}",
        error.message
    );
}

/// The CI child's golden W7 parses, re-encodes to its exact bytes and binds
/// to its own campaign and candidate.
#[test]
fn the_golden_image_receipt_is_canonical_and_bound_to_its_campaign() {
    assert_eq!(GOLDEN.len(), 1183);
    assert_eq!(sha_hex(GOLDEN), GOLDEN_SHA256);
    let receipt = image_receipt(GOLDEN, RUN, CANDIDATE).unwrap();
    assert_eq!(serde_json::to_vec(&receipt).unwrap(), GOLDEN);
    assert_eq!(receipt.schema, IMAGE_RECEIPT_SCHEMA);
    assert_eq!(receipt.digest, digest());
    assert_eq!(receipt.binary_sha256, binary());
    assert_eq!(receipt.binary_run_id, "cb2");
    assert_eq!(receipt.platform, "linux/amd64");
    assert_eq!(receipt.registry_tags.len(), 3);
}

/// Batch 81 (run D's finding): the harness's own W7, run 433ebc239389's
/// phase-1 `receipt.json` exactly as the Run's composition publishes it at
/// W1b's image-receipt locator, the same file its suite reads. G's reader
/// takes it as it is: its re-encode check passes, and it is bound to its run
/// and candidate.
const RUN_D: &[u8] =
    include_bytes!("../../../../../tests/fixtures/ha/s8-image-receipt-run-433ebc239389.json");

#[test]
fn run_ds_receipt_from_the_harness_is_canonical_and_bound_to_its_campaign() {
    assert_eq!(RUN_D.len(), 1231);
    assert_eq!(
        sha_hex(RUN_D),
        "c72979ce75011354fe1353c4be37beb8472f949a61a5aadff2661c68e9b4bd11"
    );
    let candidate = "8e53bb9ea1e79a9e269dac51218b6b7718bba88b";
    let receipt = image_receipt(RUN_D, "433ebc239389", candidate).unwrap();
    assert_eq!(serde_json::to_vec(&receipt).unwrap(), RUN_D);
    assert_eq!(
        receipt.digest,
        "sha256:1e37a5ddea2ec20cd03f98d3d8bfdb8b2a89c29b5aae0979194be912885f70b0"
    );
    assert_eq!(
        receipt.binary_sha256,
        "28b69fc52f17cea1f8fd2e3b582d42a299207749c4e1184fe8db1e5f0086e918"
    );
    assert_eq!(receipt.platform, "linux/amd64");
    refused(
        image_receipt(RUN_D, "433ebc239388", candidate),
        "another campaign's",
    );
}

/// Anything but the exact canonical bytes of a closed, printable-ASCII
/// receipt refuses, as does one that names no digest, executable hash,
/// hashing run or linux/amd64, or another campaign or candidate.
#[test]
fn an_image_receipt_that_is_not_canonical_or_not_bound_is_refused() {
    use serde_json::{Value, json};
    let text = std::str::from_utf8(GOLDEN).unwrap();
    let canonical = "is not a canonical vlite.s8-image-receipt/3";
    let names = "names no image digest, executable hash, hashing run or linux/amd64 platform";
    let mut bom = b"\xef\xbb\xbf".to_vec();
    bom.extend_from_slice(GOLDEN);
    let mut lf = GOLDEN.to_vec();
    lf.push(b'\n');
    let cases: Vec<(&str, Vec<u8>, &str)> = vec![
        ("bom", bom, canonical),
        ("lf", lf, canonical),
        (
            "space",
            text.replacen("\":\"cb2\"", "\": \"cb2\"", 1).into_bytes(),
            canonical,
        ),
        (
            "duplicate key",
            text.replacen("{", "{\"tag\":\"x\",", 1).into_bytes(),
            canonical,
        ),
        (
            "duplicate tag key",
            text.replacen(
                "\"registryTags\":{",
                "\"registryTags\":{\"vliteMeasurementOwner\":\"x\",",
                1,
            )
            .into_bytes(),
            canonical,
        ),
        (
            "member order",
            text.replacen(
                "\"buildArgs\":[],\"buildRunId\":\"cb1\"",
                "\"buildRunId\":\"cb1\",\"buildArgs\":[]",
                1,
            )
            .into_bytes(),
            canonical,
        ),
        (
            "unknown field",
            edited(|m| {
                m.insert("zzz".into(), json!("x"));
            }),
            canonical,
        ),
        (
            "missing field",
            edited(|m| {
                m.remove("binary_run_id");
            }),
            canonical,
        ),
        (
            "number",
            edited(|m| {
                m.insert("tag".into(), json!(7));
            }),
            canonical,
        ),
        (
            "control character",
            edited(|m| {
                m.insert("dockerfile".into(), json!("Docker\u{1}file"));
            }),
            canonical,
        ),
        (
            "non-ASCII",
            edited(|m| {
                m.insert("repository".into(), json!("vlite-s\u{e9}"));
            }),
            canonical,
        ),
        (
            "non-ASCII tag",
            edited(|m| {
                m["registryTags"]["vliteMeasurementOwner"] = json!("ha-h\u{e4}rness");
            }),
            canonical,
        ),
        (
            "oversized",
            edited(|m| {
                m["registryTags"]["vliteMeasurementOwner"] =
                    Value::String("x".repeat(MAX_IMAGE_RECEIPT_BYTES as usize));
            }),
            canonical,
        ),
        (
            "schema",
            edited(|m| {
                m.insert("schema".into(), json!("vlite.s8-image-receipt/2"));
            }),
            canonical,
        ),
        (
            "digest prefix",
            edited(|m| {
                m.insert("digest".into(), json!("d1".repeat(32)));
            }),
            names,
        ),
        (
            "digest case",
            edited(|m| {
                m.insert(
                    "digest".into(),
                    json!(format!("sha256:{}", "D1".repeat(32))),
                );
            }),
            names,
        ),
        (
            "digest length",
            edited(|m| {
                m.insert(
                    "digest".into(),
                    json!(format!("sha256:{}", "d1".repeat(31))),
                );
            }),
            names,
        ),
        (
            "binary case",
            edited(|m| {
                m.insert("binary_sha256".into(), json!("B7".repeat(32)));
            }),
            names,
        ),
        (
            "binary length",
            edited(|m| {
                m.insert("binary_sha256".into(), json!("b7".repeat(33)));
            }),
            names,
        ),
        (
            "empty run",
            edited(|m| {
                m.insert("binary_run_id".into(), json!(""));
            }),
            names,
        ),
        (
            "long run",
            edited(|m| {
                m.insert("binary_run_id".into(), json!("c".repeat(33)));
            }),
            names,
        ),
        (
            "run alphabet",
            edited(|m| {
                m.insert("binary_run_id".into(), json!("cb-2"));
            }),
            names,
        ),
        (
            "platform",
            edited(|m| {
                m.insert("platform".into(), json!("linux/arm64"));
            }),
            names,
        ),
        (
            "campaign",
            edited(|m| {
                m.insert("runId".into(), json!("5e7a1c0d9b2e"));
            }),
            "another campaign's or another candidate's",
        ),
        (
            "candidate",
            edited(|m| {
                m.insert(
                    "candidateSha".into(),
                    json!("c4f1d00d".repeat(4) + "c4f1d00e"),
                );
            }),
            "another campaign's or another candidate's",
        ),
    ];
    for (case, bytes, needle) in cases {
        assert_ne!(bytes, GOLDEN, "{case}");
        refused(image_receipt(&bytes, RUN, CANDIDATE), needle);
    }
    // The golden receipt is another binding's.
    refused(
        image_receipt(GOLDEN, "5e7a1c0d9b2e", CANDIDATE),
        "another campaign's",
    );
    refused(
        image_receipt(GOLDEN, RUN, &"c4f1d00d".repeat(5).replace('4', "5")),
        "another campaign's",
    );
}

/// W7 is read once, at most 16 KiB; absent, oversized or unreadable
/// refuses.
#[test]
fn the_image_receipt_is_read_once_and_bounded() {
    const NAME: &str = "evidence/receipts/v1/image.json";
    let memory = Memory::default();
    refused(read_image_receipt(&memory, NAME), "is not retained");
    memory.set_raw(NAME, GOLDEN);
    assert_eq!(read_image_receipt(&memory, NAME).unwrap(), GOLDEN);
    memory.set_raw(NAME, &vec![b' '; MAX_IMAGE_RECEIPT_BYTES as usize + 1]);
    refused(read_image_receipt(&memory, NAME), "larger than its bound");
    memory.set_raw(NAME, GOLDEN);
    memory.fault(Op::Get, NAME, Fault::Refuse, 0, 1);
    refused(read_image_receipt(&memory, NAME), "could not be read");
    // A store that returns more than it was asked for is refused too.
    let unbounded = Unbounded(Memory::default());
    unbounded.0.set_raw(NAME, GOLDEN);
    assert_eq!(read_image_receipt(&unbounded, NAME).unwrap(), GOLDEN);
    unbounded
        .0
        .set_raw(NAME, &vec![b' '; MAX_IMAGE_RECEIPT_BYTES as usize + 1]);
    refused(
        read_image_receipt(&unbounded, NAME),
        "larger than its bound",
    );
}

/// A store that ignores `get`'s bound, as a misbehaving remote could.
struct Unbounded(Memory);

impl ObjectStore for Unbounded {
    fn get(&self, name: &str, _: u64) -> Result<Blob, StoreError> {
        self.0.get(name, u64::MAX)
    }
    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        _: u64,
    ) -> Result<u64, StoreError> {
        self.0.download(name, out, u64::MAX)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.0.put(name, bytes, cond)
    }
    fn put_file(
        &self,
        name: &str,
        path: &std::path::Path,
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
}

/// `runtime()`: W7's digest, the fresh hash and this process's platform,
/// with the admitted file's filesystem, only while W7 names this very
/// executable on this platform and, in mode (b), the executable is the
/// successor member's. Every refusal of an attributed field says so.
#[test]
fn runtime_names_the_receipts_digest_only_for_the_running_executable() {
    let expected = Runtime {
        image_digest: digest(),
        binary_sha256: binary(),
        platform: Platform {
            os: "linux".into(),
            architecture: "x86_64".into(),
            filesystem: "ext4".into(),
        },
    };
    assert_eq!(
        runtime_observation(GOLDEN, RUN, CANDIDATE, &process(), &seed()).unwrap(),
        expected
    );
    let xfs = Runtime {
        platform: Platform {
            filesystem: "xfs".into(),
            ..expected.platform.clone()
        },
        ..expected.clone()
    };
    assert_eq!(
        runtime_observation(
            GOLDEN,
            RUN,
            CANDIDATE,
            &process(),
            &claimed("xfs", &binary())
        )
        .unwrap(),
        xfs
    );
    refused(
        runtime_observation(GOLDEN, "5e7a1c0d9b2e", CANDIDATE, &process(), &seed()),
        "another campaign's",
    );
    let mut unhashed = process();
    unhashed.binary_sha256 = None;
    refused(
        runtime_observation(GOLDEN, RUN, CANDIDATE, &unhashed, &seed()),
        "could not be hashed",
    );
    let mut other = process();
    other.binary_sha256 = Some("b8".repeat(32));
    refused(
        runtime_observation(GOLDEN, RUN, CANDIDATE, &other, &seed()),
        "attributed, not observed",
    );
    refused(
        runtime_observation(
            GOLDEN,
            RUN,
            CANDIDATE,
            &process(),
            &claimed("ext4", &"b8".repeat(32)),
        ),
        "not the claimed successor's executable",
    );
    for (os, architecture) in [
        ("windows", "x86_64"),
        ("linux", "aarch64"),
        ("macos", "x86_64"),
    ] {
        let mut elsewhere = process();
        elsewhere.os = os.into();
        elsewhere.architecture = architecture.into();
        refused(
            runtime_observation(GOLDEN, RUN, CANDIDATE, &elsewhere, &seed()),
            "linux/amd64 platform",
        );
    }
    let unparsable = Successor::Seed {
        epoch: 1,
        file: b"{}".to_vec(),
    };
    refused(
        runtime_observation(GOLDEN, RUN, CANDIDATE, &process(), &unparsable),
        "attributed, not observed",
    );
}

/// The observed process is the compiled platform and a fresh hash of the
/// running executable.
#[test]
fn the_process_is_observed_from_the_running_executable() {
    let observed = Process::observe();
    assert_eq!(observed.os, std::env::consts::OS);
    assert_eq!(observed.architecture, std::env::consts::ARCH);
    assert_eq!(observed.binary_sha256, running_binary_sha256());
    assert!(observed.binary_sha256.is_some());
}
