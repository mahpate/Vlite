//! DD-009 S7 rows owned by S3 (coordinator row split, 2026-12-02): A01, A02
//! and B04-B09, the disposable writer's admission across real processes. Each
//! row starts from S7a's bootstrap, R(2) = (2, recovering, no head, base H1,
//! no writer), and follows the rules, oracles and mutants of "S7 rows (S3)"
//! in docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s7-harness.md.
//!
//! Everything a row asserts is already in HA, so a row's first green run
//! proves nothing by itself: its red evidence is the server mutants of that
//! section, each applied to a scratch copy of the tree.
//!
//! Every test is ignored. Run them on Linux against a loopback Azurite 3.38.0
//! Blob endpoint:
//!
//! ```text
//! VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:10000/devstoreaccount1 \
//!   cargo test --locked --features server,ha-fault-barriers \
//!   --test ha_disposable_writer_admission -- --ignored --test-threads=1
//! ```
#![cfg(all(unix, feature = "server", feature = "ha-fault-barriers"))]

#[path = "support/ha_disposable_writer/mod.rs"]
mod ha_disposable_writer;

use ha_disposable_writer::blob::BlobItem;
use ha_disposable_writer::bootstrap::{self, AuthorityView, Head, Phase};
use ha_disposable_writer::capacity::sha256_hex;
use ha_disposable_writer::capture::LogEvent;
use ha_disposable_writer::control::{ArmedBarrier, BarrierPoint, BarrierScope, Control, ParkTask};
use ha_disposable_writer::fixture::{AuthorityFiles, Fixture, PolicyOptions, run_case};
use ha_disposable_writer::frames::{self, AttemptExpectation, Stream};
use ha_disposable_writer::http::{DataPort, HttpObservation, Method, RequestSpec};
use ha_disposable_writer::image_root;
use ha_disposable_writer::process::{WriterProcess, WriterSpec};
use ha_disposable_writer::refusals::{self, WRITER_AUTHORITY_UNAVAILABLE};
use ha_disposable_writer::successor::{Successor, SuccessorProbes};
use ha_disposable_writer::{HarnessResult, registered_tests, s7_test};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::time::{Duration, Instant};
use vlite::server::{AttemptOutcome, AttemptView};

/// Every registered test of this target, sorted. A row lands by adding its
/// test here, so a cfg'd-out, renamed or unignored test fails the run.
const EXPECTED_TESTS: [&str; 15] = [
    "a01_admission_before_baseline",
    "a02_byte_cap_is_exact",
    "a02_byte_cap_is_exact_grouped",
    "a02_count_cap_is_exact",
    "a02_zero_caps_admit_no_write",
    "b04_claim_is_not_readiness",
    "b04_post_bind_claim_is_not_readiness",
    "b05_fenced_writer_refuses_its_first_receipt",
    "b05_late_first_receipt_never_opens_the_latch",
    "b06_uploaded_checkpoint_is_not_a_head",
    "b06_uploaded_snapshot_is_not_a_head",
    "b07_new_write_admission_obeys_the_fence",
    "b08_commit_check_residual_answers_outcome_unknown",
    "b09_flush_residual_answers_outcome_unknown",
    "registered_tests_match_the_static_expectation",
];

/// The read probe's ID, which no row writes (rule 14).
const ABSENT: u64 = 9_000_001;
/// The successor's designated write (rule 11).
const SUCCESSOR_PUT: u64 = 9_000_002;
/// A row's own first write.
const NEW: u64 = 1;
/// The manual snapshot that decision 12a admits on ownership alone.
const RUN: &str = "/v1/admin/cloud-backup/run";
/// The archive status view that decision 12c admits before the baseline.
const STATUS: &str = "/v1/admin/cloud-backup";

/// A02's refusal, at request admission or at a frame's reservation, once
/// the unarchived budget has no room for one more commit.
const EXCEEDED: Option<&str> = Some("writer_unarchived_budget_exceeded");

fn soon(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds)
}

fn vector(id: u64) -> String {
    format!("/v1/vectors/{id}")
}

/// `PUT /v1/vectors/{id}` with a seed-dimension vector.
fn put(id: u64) -> RequestSpec {
    RequestSpec::put_json(&vector(id), &json!({"vector": [1.0, 2.0, 3.0]}))
}

/// [`put`] with a payload of `len` zero bytes (`payload_base64`).
fn put_payload(id: u64, len: usize) -> RequestSpec {
    let payload = "AAAA".repeat(len / 3) + ["", "AA==", "AAA="][len % 3];
    RequestSpec::put_json(
        &vector(id),
        &json!({"vector": [1.0, 2.0, 3.0], "payload_base64": payload}),
    )
}

fn search() -> RequestSpec {
    RequestSpec::post_json("/v1/search", &json!({"vector": [1.0, 2.0, 3.0], "k": 1}))
}

/// An HTTP oracle (rule 2): the status, the body's `error.code` (none for a
/// success or an empty body) and `x-vlite-epoch`.
fn answer(response: &HttpObservation) -> (u16, Option<String>, Option<String>) {
    let code = response
        .json()
        .ok()
        .and_then(|body| body["error"]["code"].as_str().map(str::to_owned));
    let epoch = response.header("x-vlite-epoch").map(str::to_owned);
    (response.status, code, epoch)
}

/// The oracle of an answer `status` with `code`, at `epoch`.
fn expect(status: u16, code: Option<&str>, epoch: u64) -> (u16, Option<String>, Option<String>) {
    (status, code.map(str::to_owned), Some(epoch.to_string()))
}

/// Sends `request` alone and asserts its exact oracle (rule 2).
fn probe(
    port: &DataPort,
    request: RequestSpec,
    status: u16,
    code: Option<&str>,
    epoch: u64,
) -> HarnessResult<HttpObservation> {
    let what = format!("{request:?}");
    let response = port.call(&request, soon(10))?;
    assert_eq!(
        answer(&response),
        expect(status, code, epoch),
        "{what}: {response:?}"
    );
    Ok(response)
}

/// The writer's database file length and valid log end, from `GET /metrics`
/// (rule 12). Any appended frame moves the log end.
fn database_size(port: &DataPort) -> HarnessResult<(u64, u64)> {
    let metrics = port.call(&RequestSpec::get("/metrics"), soon(10))?;
    assert_eq!(metrics.status, 200, "{metrics:?}");
    let metrics = metrics.json()?;
    let field = |name: &str| {
        metrics[name]
            .as_u64()
            .unwrap_or_else(|| panic!("{name}: {metrics}"))
    };
    Ok((field("database_bytes"), field("database_valid_bytes")))
}

/// A bounded poll of the archive status view (decision 12c) until its
/// archive's `last_checkpoint_sequence` is `sequence`. The runtime records
/// it only after the checkpoint's receipt was confirmed.
fn checkpointed(port: &DataPort, sequence: u64, epoch: u64) -> HarnessResult<Value> {
    let deadline = soon(30);
    loop {
        let view = probe(port, RequestSpec::get(STATUS), 200, None, epoch)?.json()?;
        if view["status"]["archive"]["last_checkpoint_sequence"].as_u64() == Some(sequence) {
            return Ok(view);
        }
        assert!(
            Instant::now() < deadline,
            "no checkpoint at {sequence}: {view}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Both of the fixture's containers, listed whole, by container and name.
type Listing = BTreeMap<(String, String), BlobItem>;

/// Rule 7's checkpoint: every object of both containers.
fn listing(fixture: &Fixture) -> HarnessResult<Listing> {
    let mut objects = Listing::new();
    for container in fixture.containers().names() {
        for item in fixture.list_blobs(container, "")? {
            objects.insert((container.to_owned(), item.name.clone()), item);
        }
    }
    Ok(objects)
}

/// Rule 7: nothing listed at `earlier` is gone. A data object is written
/// only by create, so it also keeps its ETag and length. The coordination
/// container's records (the authority record and set records) are updated
/// in place by conditional writes, so only their presence is checked.
fn nothing_deleted(fixture: &Fixture, earlier: &Listing, what: &str) -> HarnessResult<()> {
    let now = listing(fixture)?;
    let data = fixture.containers().data().to_owned();
    for (key, item) in earlier {
        let later = now
            .get(key)
            .unwrap_or_else(|| panic!("{what}: {}/{} was deleted", key.0, key.1));
        if key.0 == data {
            assert_eq!(later, item, "{what}: data object {} changed", key.1);
        }
    }
    Ok(())
}

/// The authority's object prefix, from its target file.
fn prefix(files: &AuthorityFiles) -> String {
    let target: Value = serde_json::from_slice(&std::fs::read(&files.target).unwrap()).unwrap();
    target["prefix"]
        .as_str()
        .expect("the target's prefix")
        .to_owned()
}

/// Epoch `epoch`'s first-head receipt (`writer_first_head::first_head_name`).
fn first_head_name(files: &AuthorityFiles, epoch: u64) -> String {
    format!(
        "{}writer-attempts/v1/e-{epoch:020}/first-head.json",
        prefix(files)
    )
}

/// Epoch `epoch`'s claim receipt (`image::CLAIM_FILE`, beside the first head).
fn claim_name(files: &AuthorityFiles, epoch: u64) -> String {
    format!(
        "{}writer-attempts/v1/e-{epoch:020}/claim.json",
        prefix(files)
    )
}

/// Epoch `epoch`'s admission record (`writer_admission::admission_name`): written only once the
/// latch opened under the claim.
fn admission_name(files: &AuthorityFiles, epoch: u64) -> String {
    format!(
        "{}writer-attempts/v1/e-{epoch:020}/admission.json",
        prefix(files)
    )
}

/// The serving tuple S_A(E,H) over `claimed`: serving at `head`, with the
/// revision and ETag `served` read.
fn serving(claimed: &AuthorityView, head: &Head, served: &AuthorityView) -> AuthorityView {
    AuthorityView {
        phase: Phase::Serving,
        head: Some(head.clone()),
        revision: served.revision.clone(),
        etag: served.etag.clone(),
        ..claimed.clone()
    }
}

/// How many of `events` are `name`.
fn named_count(events: &[LogEvent], name: &str) -> usize {
    events.iter().filter(|event| event.event == name).count()
}

/// `writer`'s stdout frames so far, in order.
fn stdout_frames(writer: &WriterProcess) -> Vec<String> {
    writer
        .ring()
        .frames
        .into_iter()
        .filter(|frame| frame.stream == Stream::Stdout)
        .map(|frame| frame.text)
        .collect()
}

/// Whether `writer` printed a data listener.
fn listening(writer: &WriterProcess) -> bool {
    stdout_frames(writer)
        .iter()
        .any(|frame| frame.starts_with("LISTENING"))
}

/// The stderr frame number of `writer`'s startup refusal line. Its ring must
/// have kept every frame, so the number orders it against the log events.
fn refusal_seq(writer: &WriterProcess) -> u64 {
    let ring = writer.ring();
    assert_eq!(ring.dropped, 0, "{}", ring.report());
    let lines: Vec<u64> = ring
        .frames
        .iter()
        .filter(|frame| frame.stream == Stream::Stderr)
        .filter(|frame| matches!(frames::parse_refusal_line(&frame.text), Ok(Some(_))))
        .map(|frame| frame.seq)
        .collect();
    let [line] = lines.as_slice() else {
        panic!("exactly one refusal line: {lines:?}\n{}", ring.tail(20))
    };
    *line
}

/// The one attempt at `epoch`: claimed (R present), never quarantined (no Q).
fn the_claimed_attempt(
    files: &AuthorityFiles,
    lineage: &str,
    epoch: u64,
) -> HarnessResult<AttemptView> {
    let attempts = image_root::attempts(files, lineage, epoch)?;
    let [attempt] = attempts.as_slice() else {
        panic!("exactly one attempt at E={epoch}: {attempts:#?}")
    };
    assert!(
        matches!(&attempt.outcome, AttemptOutcome::Claimed(claim) if claim.claim_epoch == epoch),
        "R present and no Q at E={epoch}: {attempt:#?}"
    );
    Ok(attempt.clone())
}

/// T(X): the transfer's exact outcome, recovering at the next epoch with no
/// writer and no head, and `x` frozen as the base.
fn transferred_to(current: &AuthorityView, x: &Head, after: &AuthorityView) -> AuthorityView {
    AuthorityView {
        epoch: current.epoch + 1,
        phase: Phase::Recovering,
        writer_present: false,
        head: None,
        base: Some(x.clone()),
        revision: after.revision.clone(),
        etag: after.etag.clone(),
        ..current.clone()
    }
}

/// Rule 11's successor B (S7a's request 13): no control, on its own image root `b/` (section
/// 1), at the transferred epoch, from the base X the transfer froze. `start_successor` returns B
/// at S_B(E+1,H_B;X), or the first of rule 11's oracles it failed: `LISTENING`, its confirmed
/// baseline, `/ready` 200, the absent read 404 and the designated write read back, each with the
/// new epoch; R_B, restored from X, as the one attempt on B's root; then `show` exactly S_B.
/// `bound` bounds B's whole start. B keeps serving until the fixture stops it.
fn successor(
    fixture: &mut Fixture,
    files: &AuthorityFiles,
    transferred: &AuthorityView,
    bound: Instant,
) -> HarnessResult<Successor> {
    let probes = SuccessorProbes {
        absent: ABSENT,
        seeds: Vec::new(),
        designated: SUCCESSOR_PUT,
        vector: vec![1.0, 2.0, 3.0],
    };
    fixture.start_successor("writer-b", files, "b", transferred, &probes, bound)
}

/// B05's shared start: A's post-bind worker parked at `after-first-head-before-ready@1`, with
/// its first head H_A at the authority but its receipt not yet applied to the latch.
struct FirstHeadParked {
    files: AuthorityFiles,
    lineage: String,
    epoch: u64,
    nonce: String,
    a: WriterProcess,
    control: Control,
    port: DataPort,
    parked: ArmedBarrier,
    s_a: AuthorityView,
    h_a: Head,
    r_a: AttemptView,
    listed: Listing,
}

/// Arms `after-first-head-before-ready@1` before `continue`, then waits for A's listener and the
/// arrival. `show` is then exactly S_A(2,H_A), with H_A epoch 2's head at C0, R_A binds A's nonce
/// and H1 with no Q_A, and data and `/ready` still answer 503 `writer_archive_not_ready`.
fn first_head_parked(fixture: &mut Fixture, label: &str) -> HarnessResult<FirstHeadParked> {
    let files = fixture.authority_files(label)?;
    let boot = fixture.bootstrap("boot", &files)?;
    let (epoch, h1) = (boot.epoch(), boot.base().clone());
    let lineage = boot.lineage().to_owned();
    let expected = AttemptExpectation {
        tenant: files.scope_id.clone(),
        epoch,
    };
    let capability = fixture.capability(&format!("{label}-a"))?;
    let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
    let mut control = a.wait_control(soon(30))?;
    control.go()?;
    let site = control.wait_attempt(&expected, soon(30))?;
    let parked = control.arm(
        BarrierPoint::AfterFirstHeadBeforeReady,
        BarrierScope::Attempt,
        NonZeroU32::MIN,
    )?;
    control.continue_attempt()?;
    let port = a.wait_listening(soon(30))?;
    control.wait_arrival(&parked, soon(45))?;
    let served = fixture.show("show-first-head", &files)?;
    let h_a = served.head.clone().expect("H_A");
    let c_a = AuthorityView {
        writer_present: true,
        ..boot.recovering.clone()
    };
    let s_a = serving(&c_a, &h_a, &served);
    assert_eq!(served, s_a, "S_A(2,H_A)");
    assert_eq!(
        (h_a.epoch, h_a.sequence),
        (epoch, h1.sequence),
        "H_A is epoch 2's head at C0"
    );
    let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
    assert_eq!(
        (&r_a.nonce, &r_a.base_set_id),
        (&site.attempt, &h1.set_id),
        "R_A binds A's nonce and H1"
    );
    for request in [
        RequestSpec::get(&vector(ABSENT)),
        RequestSpec::get("/ready"),
    ] {
        probe(&port, request, 503, Some("writer_archive_not_ready"), epoch)?;
    }
    let listed = listing(fixture)?;
    Ok(FirstHeadParked {
        files,
        lineage,
        epoch,
        nonce: site.attempt.clone(),
        a,
        control,
        port,
        parked,
        s_a,
        h_a,
        r_a,
        listed,
    })
}

/// The fields that bind a first-head receipt: the claim's epoch, the attempt's nonce, and the
/// head's set and sequence.
fn first_head_binding(receipt: &Value) -> (Option<u64>, Option<&str>, Option<&str>, Option<u64>) {
    (
        receipt["epoch"].as_u64(),
        receipt["attempt_nonce"].as_str(),
        receipt["head"]["set_id"].as_str(),
        receipt["head"]["sequence"].as_u64(),
    )
}

/// B06's shared start: A serving at its worker's baseline H_A (rule 13), with its control.
struct Baselined {
    files: AuthorityFiles,
    lineage: String,
    epoch: u64,
    a: WriterProcess,
    control: Control,
    port: DataPort,
    s_a: AuthorityView,
    h_a: Head,
    r_a: AttemptView,
}

/// Starts A with a control and no barrier, and waits for its worker's baseline (rule 13): `show`
/// is then exactly S_A(2,H_A), with H_A epoch 2's head at C0, and R_A is A's one attempt.
fn worker_baseline(fixture: &mut Fixture, label: &str) -> HarnessResult<Baselined> {
    let files = fixture.authority_files(label)?;
    let boot = fixture.bootstrap("boot", &files)?;
    let (epoch, c0) = (boot.epoch(), boot.base().sequence);
    let lineage = boot.lineage().to_owned();
    let expected = AttemptExpectation {
        tenant: files.scope_id.clone(),
        epoch,
    };
    let capability = fixture.capability(&format!("{label}-a"))?;
    let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
    let mut control = a.wait_control(soon(30))?;
    control.go()?;
    control.wait_attempt(&expected, soon(30))?;
    control.continue_attempt()?;
    let port = a.wait_listening(soon(30))?;
    a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
    a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
    let served = fixture.show("show-baseline", &files)?;
    let h_a = served.head.clone().expect("H_A");
    let claimed = AuthorityView {
        writer_present: true,
        ..boot.recovering.clone()
    };
    let s_a = serving(&claimed, &h_a, &served);
    assert_eq!(served, s_a, "S_A(2,H_A)");
    assert_eq!(
        (h_a.epoch, h_a.sequence),
        (epoch, c0),
        "H_A is epoch 2's head at C0"
    );
    let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
    Ok(Baselined {
        files,
        lineage,
        epoch,
        a,
        control,
        port,
        s_a,
        h_a,
        r_a,
    })
}

/// A set record in the coordination container, by name.
fn set_record(fixture: &Fixture, name: &str) -> HarnessResult<Value> {
    let blob = fixture.get_blob(fixture.containers().coord(), name)?;
    Ok(serde_json::from_slice(&blob.bytes).expect("a set record is JSON"))
}

/// The probes a fenced A answers with 503 `writer_authority_unavailable` (rule 5).
fn fenced_probes() -> [RequestSpec; 3] {
    [
        RequestSpec::get(&vector(ABSENT)),
        put(NEW),
        RequestSpec::get("/ready"),
    ]
}

/// How much `database_size` grew from `before` to `after`, in both of its fields.
fn grown(before: (u64, u64), after: (u64, u64)) -> (u64, u64) {
    let grew = |from: u64, to: u64| {
        to.checked_sub(from)
            .unwrap_or_else(|| panic!("shrank: {before:?} to {after:?}"))
    };
    (grew(before.0, after.0), grew(before.1, after.1))
}

/// A02's calibration (request 12): f, how much one PUT with an 8-byte payload grows H1's file.
/// A legacy writer serves a private copy of `h1` and takes, through the same `put_in` path, the
/// PUTs A will append, with the same IDs: ids 1 and 2 with 8 bytes, then id 3 with 7. Each frame
/// is fixed-width, so ids 1 and 2 must each grow the file by the same f, and id 3 by f - 1. A
/// mismatch fails the row; nothing is adjusted to fit. The legacy writer answers without an
/// epoch, and stops before A starts.
fn calibrate(fixture: &mut Fixture, h1: &Path) -> HarnessResult<u64> {
    let copy = fixture.private_copy(h1, "h1.vlite")?;
    let mut legacy = fixture.spawn_writer("calibrate", WriterSpec::legacy_existing(&copy))?;
    let port = legacy.wait_listening(soon(30))?;
    let mut growth = Vec::new();
    for (id, len) in [(1, 8), (2, 8), (3, 7)] {
        let before = database_size(&port)?;
        let response = port.call(&put_payload(id, len), soon(10))?;
        assert_eq!(
            answer(&response),
            (204, None, None),
            "calibration PUT {id}: {response:?}"
        );
        growth.push(grown(before, database_size(&port)?));
    }
    let f = growth[0].0;
    assert_eq!(
        growth,
        [(f, f), (f, f), (f - 1, f - 1)],
        "f per 8-byte PUT, f - 1 for 7 bytes"
    );
    println!("A02 calibration: f = {f} bytes per 8-byte PUT");
    let stopped = legacy.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
    assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
    Ok(f)
}

/// Writes `caps` as `files`' archive policy, in place. A02's byte cap comes from the
/// calibration, which needs H1's file and so follows the bootstrap; A reads the policy only at
/// its start. H1's set keeps the capture of the policy it was published under.
fn write_policy(files: &AuthorityFiles, caps: &PolicyOptions) {
    let target: Value = serde_json::from_slice(&std::fs::read(&files.target).unwrap()).unwrap();
    let policy = serde_json::to_vec_pretty(&caps.policy(&target)).unwrap();
    std::fs::write(&files.policy, policy).expect("rewrite the archive policy");
}

/// A02's byte caps, `grouped` with `--group-commit --group-commit-requests 8
/// --group-commit-delay-ms 0`. After the calibration, A runs with caps of 64 commits and
/// 3f - 1 bytes and takes its worker's baseline H_A at C0. Two 8-byte PUTs grow its file by
/// exactly f each. A third 8-byte PUT passes request admission (backlog 2f, below the cap), but
/// its frame's reservation projects 3f and refuses it before any byte is appended; a 7-byte PUT
/// projects exactly 3f - 1 and is admitted. At the cap, `/ready` and a 1-byte PUT answer 503
/// `writer_unarchived_budget_exceeded` until the manual run's snapshot moves the head to C0+3.
/// A stops cleanly, having confirmed its baseline once, and nothing is deleted.
fn byte_cap(fixture: &mut Fixture, label: &str, grouped: bool) -> HarnessResult<()> {
    let files = fixture.authority_files(label)?;
    let boot = fixture.bootstrap("boot", &files)?;
    let (epoch, lineage, c0) = (
        boot.epoch(),
        boot.lineage().to_owned(),
        boot.base().sequence,
    );
    // Step 1: calibrate, then A's caps: 64 commits and 3f - 1 bytes.
    let f = calibrate(fixture, &boot.seed.database())?;
    let caps = PolicyOptions {
        max_unarchived_commits: 64,
        max_unarchived_bytes: 3 * f - 1,
        ..PolicyOptions::default()
    };
    write_policy(&files, &caps);
    let spec = if grouped {
        files.disposable().group_commit(8, 0)
    } else {
        files.disposable()
    };
    let mut a = fixture.spawn_writer("writer-a", spec)?;
    let port = a.wait_listening(soon(30))?;
    // Rule 13: a baseline from the worker.
    a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
    a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
    let served = fixture.show("show-baseline", &files)?;
    let h_a = served.head.clone().expect("H_A");
    let claimed = AuthorityView {
        writer_present: true,
        ..boot.recovering.clone()
    };
    let s_a = serving(&claimed, &h_a, &served);
    assert_eq!(served, s_a, "S_A(2,H_A)");
    assert_eq!((h_a.epoch, h_a.sequence), (epoch, c0));
    let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
    let listed = listing(fixture)?;
    // Step 2: two 8-byte PUTs, each exactly f.
    for id in [1, 2] {
        let before = database_size(&port)?;
        probe(&port, put_payload(id, 8), 204, None, epoch)?;
        assert_eq!(
            grown(before, database_size(&port)?),
            (f, f),
            "PUT {id} appends f"
        );
    }
    // Step 3: an 8-byte PUT 3 would reach 3f, past the cap: refused before its append.
    let size = database_size(&port)?;
    probe(&port, put_payload(3, 8), 503, EXCEEDED, epoch)?;
    assert_eq!(database_size(&port)?, size, "no frame was appended");
    probe(
        &port,
        RequestSpec::get(&vector(3)),
        404,
        Some("not_found"),
        epoch,
    )?;
    probe(&port, RequestSpec::get("/ready"), 200, None, epoch)?;
    // Step 4: a 7-byte PUT 3 reaches the cap exactly, and equality is admitted.
    probe(&port, put_payload(3, 7), 204, None, epoch)?;
    assert_eq!(
        grown(size, database_size(&port)?),
        (f - 1, f - 1),
        "PUT 3 appends f - 1"
    );
    // Step 5: at the cap, request admission refuses.
    probe(&port, RequestSpec::get("/ready"), 503, EXCEEDED, epoch)?;
    let size = database_size(&port)?;
    probe(&port, put_payload(4, 1), 503, EXCEEDED, epoch)?;
    assert_eq!(database_size(&port)?, size, "no frame was appended");
    probe(
        &port,
        RequestSpec::get(&vector(4)),
        404,
        Some("not_found"),
        epoch,
    )?;
    assert_eq!(
        fixture.show("show-exhausted", &files)?,
        s_a,
        "still S_A(2,H_A)"
    );
    // Step 6: a snapshot receipt frees the budget.
    let run = probe(&port, RequestSpec::post_empty(RUN), 201, None, epoch)?.json()?;
    let snapshot = fixture.show("show-snapshot", &files)?;
    let h_a2 = snapshot.head.clone().expect("H_A2");
    assert_eq!(snapshot, serving(&claimed, &h_a2, &snapshot), "S_A(2,H_A2)");
    assert_eq!((h_a2.epoch, h_a2.sequence), (epoch, c0 + 3), "{h_a2:?}");
    assert_eq!(run["set_id"].as_str(), Some(h_a2.set_id.as_str()), "{run}");
    probe(&port, RequestSpec::get("/ready"), 200, None, epoch)?;
    probe(&port, put_payload(4, 1), 204, None, epoch)?;
    // A stops cleanly: one baseline confirmation, never fenced.
    let stopped = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
    assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
    let events = a.events_after_exit()?;
    assert_eq!(named_count(&events, "writer_archive_baseline_confirmed"), 1);
    assert_eq!(named_count(&events, "writer_fenced"), 0);
    assert_eq!(
        the_claimed_attempt(&files, &lineage, epoch)?,
        r_a,
        "R_A and no Q_A"
    );
    nothing_deleted(fixture, &listed, label)
}

/// B08 and B09: after the worker's baseline H_A, with A's monitor and shutdown parked, a PUT
/// parks at `barrier` on its own request, after its commit check and before its local commit
/// (B08) or its append and sync (B09), holding A's database lock. The control transfers the
/// authority to T(H_A), and B, on its own root, reaches S_B(3,H_B;H_A) while A holds the PUT.
/// Released, A commits into its own file and its acknowledgement check fences it (2, 3): the
/// PUT answers 502 `write_outcome_unknown`. B's file and its 404 for the ID are untouched. A
/// refuses every route and exits 1; only then does a scratch copy of its database show the
/// write as its only commit after C0, while `show` stays S_B.
fn commit_residual(fixture: &mut Fixture, label: &str, barrier: BarrierPoint) -> HarnessResult<()> {
    let Baselined {
        files,
        lineage,
        epoch,
        a,
        mut control,
        port,
        s_a,
        h_a,
        r_a,
    } = worker_baseline(fixture, label)?;
    let c0 = h_a.sequence;
    // Step 1: A's file before the write (rule 12: never read while the PUT holds the lock).
    let size = database_size(&port)?;
    let listed = listing(fixture)?;
    let monitor = control.park(ParkTask::Monitor, soon(15))?;
    // Rule 6: everything up to the monitor's unpark fits the control timeout (30 s).
    let bound = soon(25);
    assert!(monitor.entered.is_some(), "the monitor parks: {monitor:?}");
    let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
    assert_eq!(
        shutdown.entered, None,
        "the shutdown parks only once A stops"
    );
    let request = port.next_request_id()?;
    let parked = control.arm(barrier, BarrierScope::Request(request), NonZeroU32::MIN)?;
    let pending = port.begin_call(&put(NEW), soon(90))?;
    control.wait_arrival(&parked, soon(30))?;
    // Step 2: T(H_A), and B from H_A while A holds the PUT.
    let transfer = control.prepare_transfer(&s_a)?;
    let after = fixture.show("show-transferred", &files)?;
    assert_eq!(
        bootstrap::check_transferred(&s_a, &transfer, &after),
        Ok(())
    );
    let t_h_a = transferred_to(&s_a, &h_a, &after);
    assert_eq!(after, t_h_a, "T(H_A)");
    let b = successor(fixture, &files, &t_h_a, bound)?;
    let missing = || RequestSpec::get(&vector(NEW));
    probe(&b.port, missing(), 404, Some("not_found"), epoch + 1)?;
    let b_size = database_size(&b.port)?;
    // Step 3: released, A commits locally, and its acknowledgement check fences it.
    control.release(&parked, soon(30))?;
    let answered = pending.finish(soon(30))?;
    assert_eq!(
        answer(&answered),
        expect(502, Some("write_outcome_unknown"), epoch),
        "{answered:?}"
    );
    let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
    let observed = (
        fenced.fields["local_epoch"].as_u64(),
        fenced.fields["observed_epoch"].as_u64(),
    );
    assert_eq!(
        observed,
        (Some(epoch), Some(epoch + 1)),
        "{}",
        fenced.fields
    );
    control.unpark(ParkTask::Monitor)?;
    // Step 4: A's file grew; B's did not, and B still lacks the write.
    control.wait_parked(ParkTask::Shutdown, soon(15))?;
    let grown = database_size(&port)?;
    assert!(
        grown.0 > size.0,
        "A committed into its own file: {size:?} to {grown:?}"
    );
    assert_eq!(database_size(&b.port)?, b_size, "B's file is untouched");
    probe(&b.port, missing(), 404, Some("not_found"), epoch + 1)?;
    // Step 5: A refuses every route and exits 1; only then is its database copied.
    for request in fenced_probes() {
        probe(
            &port,
            request,
            503,
            Some("writer_authority_unavailable"),
            epoch,
        )?;
    }
    control.unpark(ParkTask::Shutdown)?;
    let status = a.wait_exit(soon(30))?;
    assert_eq!(status.code(), Some(1), "{status:?}");
    let events = a.events_after_exit()?;
    assert_eq!(named_count(&events, "writer_fenced"), 1);
    let copy = fixture.attempt_copy(&files, &r_a, "a.vlite")?;
    assert_eq!(
        copy.revision(NEW)?,
        Some(c0 + 1),
        "A's copy holds the write, at C0+1"
    );
    let log = copy.log_after(c0)?;
    assert_eq!(
        (log.base_sequence, log.last_sequence, log.head_sequence),
        (c0, c0 + 1, c0 + 1),
        "the write is the copy's only commit after C0"
    );
    assert_eq!(
        fixture.show("show-after-a", &files)?,
        b.record,
        "still S_B(3,H_B;H_A)"
    );
    assert_eq!(
        the_claimed_attempt(&files, &lineage, epoch)?,
        r_a,
        "R_A unchanged"
    );
    nothing_deleted(fixture, &listed, label)
}

s7_test! {
    /// A01, admission before the baseline: A's post-bind worker parks before its first head
    /// (`after-claim-before-first-head@2`) while A listens. Before any receipt every data route,
    /// `/ready`, and every wrong method or path near the two exemptions answers 503
    /// `writer_archive_not_ready` with epoch 2; only the status view, the diagnostics and the
    /// manual run are admitted. The run parks at its first head (`after-first-head-before-ready@1`):
    /// H_A is the authority's head, yet beside the pending run (request 7) the data path and
    /// `/ready` stay closed and no first-head receipt exists. Released, the run publishes the
    /// receipt, confirms H_A at C0, and then records its admission: epoch 2's `admission.json`
    /// binds the claim's and the receipt's exact bytes, H_A, and the authority the opening read.
    /// Released, the worker takes its own baseline, which records nothing; then the data path
    /// opens. A stops cleanly, having confirmed its baseline and recorded its admission once, and
    /// nothing is deleted.
    fn a01_admission_before_baseline() {
        run_case("a01", |fixture| {
            let files = fixture.authority_files("a01")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
            let c0 = h1.sequence;
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("a01-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            let site = control.wait_attempt(&expected, soon(30))?;
            // Step 1: the post-bind worker's park and the run's first-head park, both acknowledged
            // before `continue`.
            let worker = control.arm(BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, NonZeroU32::new(2).unwrap())?;
            let first_head = control.arm(BarrierPoint::AfterFirstHeadBeforeReady, BarrierScope::Attempt, NonZeroU32::MIN)?;
            control.continue_attempt()?;
            // Step 2: A listens while its worker is parked before the run slot.
            let port = a.wait_listening(soon(30))?;
            control.wait_arrival(&worker, soon(30))?;
            let claimed = fixture.show("show-claimed", &files)?;
            let c_a = AuthorityView { writer_present: true, revision: claimed.revision.clone(), etag: claimed.etag.clone(), ..boot.recovering.clone() };
            assert_eq!(claimed, c_a, "C_A(2)");
            let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
            assert_eq!((&r_a.nonce, &r_a.base_set_id), (&site.attempt, &h1.set_id), "R_A binds A's nonce and H1");
            let listed = listing(fixture)?;
            // Step 3: closed before any receipt, one request at a time.
            let closed = [
                RequestSpec::get(&vector(ABSENT)),
                put(NEW),
                search(),
                RequestSpec::get("/v1/database"),
                RequestSpec::get("/v1/admin/cloud-backup/sets"),
                RequestSpec::get("/ready"),
                RequestSpec::new(Method::Put, RUN),
                RequestSpec::get(RUN),
                RequestSpec::post_empty(&format!("{RUN}/")),
                RequestSpec::post_empty(STATUS),
                RequestSpec::new(Method::Put, STATUS),
                RequestSpec::get(&format!("{STATUS}/")),
            ];
            for request in closed {
                probe(&port, request, 503, Some("writer_archive_not_ready"), epoch)?;
            }
            let head = probe(&port, RequestSpec::head(STATUS), 503, None, epoch)?;
            assert!(head.body.is_empty(), "{head:?}");
            let view = probe(&port, RequestSpec::get(STATUS), 200, None, epoch)?.json()?;
            assert_eq!(view["status"]["published"], 0, "{view}");
            let caps = json!({"max_unarchived_commits": 32, "max_unarchived_bytes": 8 * 1024 * 1024});
            assert_eq!(view["policy"]["disposable_writer"], caps, "{view}");
            for path in ["/health", "/metrics", "/v1/admin/serve-status"] {
                probe(&port, RequestSpec::get(path), 200, None, epoch)?;
            }
            // Step 4: the manual run parks at its first head, the only path to this attempt-site
            // occurrence while the worker is parked; the step's probes go beside it (request 7).
            let mut run = port.begin_call(&RequestSpec::post_empty(RUN), soon(60))?;
            let arrival = control.wait_arrival(&first_head, soon(30))?;
            run.arrived_at_exclusive_site(&arrival)?;
            let served = fixture.show("show-first-head", &files)?;
            let h_a = served.head.clone().expect("H_A");
            assert_eq!(served, serving(&c_a, &h_a, &served), "S_A(2,H_A) while the run is parked");
            assert_eq!((h_a.epoch, h_a.sequence), (epoch, c0), "H_A is epoch 2's head at C0");
            probe(&port, RequestSpec::get(&vector(ABSENT)), 503, Some("writer_archive_not_ready"), epoch)?;
            probe(&port, RequestSpec::get("/ready"), 503, Some("writer_archive_not_ready"), epoch)?;
            probe(&port, RequestSpec::get(STATUS), 200, None, epoch)?;
            let receipt_name = first_head_name(&files, epoch);
            let early = fixture.list_blobs(fixture.containers().coord(), &receipt_name)?;
            assert!(early.is_empty(), "no first-head receipt while the run is parked: {early:?}");
            let parked = a.event_cursor();
            // Step 5: released, the run publishes the receipt, then confirms H_A at C0; neither
            // event was kept while it was parked.
            control.release(&first_head, soon(30))?;
            let answered = run.finish(soon(30))?;
            assert_eq!(answer(&answered), expect(201, None, epoch), "{answered:?}");
            let body = answered.json()?;
            assert_eq!(body["set_id"].as_str(), Some(h_a.set_id.as_str()), "{body}");
            let published = a.wait_event_from(parked, soon(10), "writer_first_head_published", |_| true)?;
            let confirmed = a.wait_event_from(parked, soon(10), "writer_archive_baseline_confirmed", |_| true)?;
            assert!(published.seq < confirmed.seq, "the receipt precedes the confirmation");
            assert_eq!(confirmed.fields["archived_sequence"].as_u64(), Some(c0), "{}", confirmed.fields);
            let receipt = fixture.get_blob(fixture.containers().coord(), &receipt_name)?;
            let receipt_sha256 = sha256_hex(&receipt.bytes);
            let receipt: Value = serde_json::from_slice(&receipt.bytes).expect("the first-head receipt is JSON");
            let bound = (receipt["epoch"].as_u64(), receipt["attempt_nonce"].as_str(), receipt["head"]["set_id"].as_str(), receipt["head"]["sequence"].as_u64());
            assert_eq!(bound, (Some(epoch), Some(site.attempt.as_str()), Some(h_a.set_id.as_str()), Some(c0)), "{receipt}");
            // The opening's admission record, published after the confirmation: it binds the
            // claim's and the receipt's exact bytes, H_A, and S_A(2,H_A), the authority the
            // opening revalidation read.
            let recorded = a.wait_event_from(parked, soon(10), "writer_admission_published", |_| true)?;
            assert!(confirmed.seq < recorded.seq, "the record follows the opening");
            let claim = fixture.get_blob(fixture.containers().coord(), &claim_name(&files, epoch))?;
            let record = fixture.get_blob(fixture.containers().coord(), &admission_name(&files, epoch))?;
            let record: Value = serde_json::from_slice(&record.bytes).expect("the admission record is JSON");
            assert_eq!(record["schema"].as_str(), Some("vlite.writer-admission/1"), "{record}");
            let bound = (record["epoch"].as_u64(), record["attempt_nonce"].as_str(), record["claim_receipt_sha256"].as_str(), record["first_head_sha256"].as_str());
            let claim_sha256 = sha256_hex(&claim.bytes);
            assert_eq!(bound, (Some(epoch), Some(site.attempt.as_str()), Some(claim_sha256.as_str()), Some(receipt_sha256.as_str())), "{record}");
            let opened = (record["opened_head"]["set_id"].as_str(), record["opened_head"]["sequence"].as_u64(), record["opened_revision"].as_str(), record["opened_etag"].as_str());
            assert_eq!(opened, (Some(h_a.set_id.as_str()), Some(c0), Some(served.revision.as_str()), served.etag.as_deref()), "{record}");
            // Step 6: released, the worker takes its own baseline.
            control.release(&worker, soon(30))?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let rebased = fixture.show("show-worker-baseline", &files)?;
            let h_a2 = rebased.head.clone().expect("H_A2");
            assert_eq!(rebased, serving(&c_a, &h_a2, &rebased), "S_A(2,H_A2)");
            assert!(h_a2.epoch == epoch && h_a2.set_id != h_a.set_id, "{h_a2:?}");
            // Step 7: open.
            probe(&port, RequestSpec::get("/ready"), 200, None, epoch)?;
            probe(&port, RequestSpec::get(&vector(ABSENT)), 404, Some("not_found"), epoch)?;
            probe(&port, put(NEW), 204, None, epoch)?;
            probe(&port, RequestSpec::get(&vector(NEW)), 200, None, epoch)?;
            // Step 8: A stops cleanly; it confirmed its baseline once and was never fenced.
            let stopped = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
            let events = a.events_after_exit()?;
            assert_eq!(named_count(&events, "writer_archive_baseline_confirmed"), 1);
            assert_eq!(named_count(&events, "writer_admission_published"), 1);
            assert_eq!(named_count(&events, "writer_fenced"), 0);
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A and no Q_A");
            nothing_deleted(fixture, &listed, "A01")?;
            Ok(())
        });
    }
}

s7_test! {
    /// A02's count cap, at 3 commits and 8 MiB. After the worker's baseline H_A at C0, three PUTs
    /// fill the cap exactly; the fourth, and `/ready`, answer 503 `writer_unarchived_budget_exceeded`
    /// without appending a frame, while reads stay open. A whole ownership recheck frees nothing
    /// and moves no head. Only a receipt frees budget: the manual run's snapshot (decision 12a,
    /// admitted at an exhausted cap) moves the head to C0+3, and a triggered checkpoint, once its
    /// receipt is in the status view, to C0+6. A stops cleanly, having confirmed its baseline
    /// once, and nothing is deleted.
    fn a02_count_cap_is_exact() {
        run_case("a02-count", |fixture| {
            let caps = PolicyOptions { max_unarchived_commits: 3, max_unarchived_bytes: 8 * 1024 * 1024, ..PolicyOptions::default() };
            let files = fixture.authority_files_with("a02c", &caps)?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, lineage, c0) = (boot.epoch(), boot.lineage().to_owned(), boot.base().sequence);
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("a02c-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            control.continue_attempt()?;
            let port = a.wait_listening(soon(30))?;
            // Rule 13: a baseline from the worker.
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let served = fixture.show("show-baseline", &files)?;
            let h_a = served.head.clone().expect("H_A");
            let claimed = AuthorityView { writer_present: true, ..boot.recovering.clone() };
            let s_a = serving(&claimed, &h_a, &served);
            assert_eq!(served, s_a, "S_A(2,H_A)");
            assert_eq!((h_a.epoch, h_a.sequence), (epoch, c0));
            let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
            let listed = listing(fixture)?;
            // Step 1: three commits fill the cap exactly.
            for id in 1..=3 {
                probe(&port, put(id), 204, None, epoch)?;
            }
            // Step 2: a fourth is refused before any frame; reads stay open.
            probe(&port, RequestSpec::get("/ready"), 503, EXCEEDED, epoch)?;
            let size = database_size(&port)?;
            probe(&port, put(4), 503, EXCEEDED, epoch)?;
            assert_eq!(database_size(&port)?, size, "no frame was appended");
            probe(&port, RequestSpec::get(&vector(4)), 404, Some("not_found"), epoch)?;
            for request in [RequestSpec::get(&vector(1)), search(), RequestSpec::get("/v1/database")] {
                probe(&port, request, 200, None, epoch)?;
            }
            // Step 3: a whole recheck after step 2 frees nothing.
            let cursor = control.journal_cursor();
            control.monitor_rechecked(cursor, soon(15))?;
            probe(&port, put(4), 503, EXCEEDED, epoch)?;
            // Step 4: no receipt, no new head.
            assert_eq!(fixture.show("show-exhausted", &files)?, s_a, "still S_A(2,H_A)");
            // Step 5: a snapshot receipt.
            let run = probe(&port, RequestSpec::post_empty(RUN), 201, None, epoch)?.json()?;
            let snapshot = fixture.show("show-snapshot", &files)?;
            let h_a2 = snapshot.head.clone().expect("H_A2");
            assert_eq!(snapshot, serving(&claimed, &h_a2, &snapshot), "S_A(2,H_A2)");
            assert_eq!((h_a2.epoch, h_a2.sequence), (epoch, c0 + 3), "{h_a2:?}");
            assert_eq!(run["set_id"].as_str(), Some(h_a2.set_id.as_str()), "{run}");
            probe(&port, RequestSpec::get("/ready"), 200, None, epoch)?;
            probe(&port, put(4), 204, None, epoch)?;
            // Step 6: a checkpoint receipt.
            for id in [5, 6] {
                probe(&port, put(id), 204, None, epoch)?;
            }
            probe(&port, put(7), 503, EXCEEDED, epoch)?;
            control.archive_trigger(soon(30))?;
            let view = checkpointed(&port, c0 + 6, epoch)?;
            assert_eq!(view["status"]["archive"]["baseline_set"].as_str(), Some(h_a2.set_id.as_str()), "{view}");
            let checkpoint = fixture.show("show-checkpoint", &files)?;
            let h_a3 = checkpoint.head.clone().expect("the checkpoint's head");
            assert_eq!(checkpoint, serving(&claimed, &h_a3, &checkpoint), "S_A(2,H_A3)");
            assert_eq!((h_a3.epoch, h_a3.set_id.as_str(), h_a3.sequence), (epoch, h_a2.set_id.as_str(), c0 + 6), "{h_a3:?}");
            probe(&port, put(7), 204, None, epoch)?;
            // A stops cleanly: one baseline confirmation, never fenced.
            let stopped = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
            let events = a.events_after_exit()?;
            assert_eq!(named_count(&events, "writer_archive_baseline_confirmed"), 1);
            assert_eq!(named_count(&events, "writer_fenced"), 0);
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A and no Q_A");
            nothing_deleted(fixture, &listed, "A02 count cap")?;
            Ok(())
        });
    }
}

s7_test! {
    /// A02's byte cap, at 64 commits and 3f - 1 bytes, where f is the calibrated growth of one
    /// 8-byte PUT (see `byte_cap`): the frame's reservation refuses a projected excess before its
    /// append, and admits reaching the cap exactly.
    fn a02_byte_cap_is_exact() {
        run_case("a02-bytes", |fixture| byte_cap(fixture, "a02b", false));
    }
}

s7_test! {
    /// A02's byte cap under group commit (`--group-commit-requests 8 --group-commit-delay-ms 0`).
    /// One PUT at a time, each PUT is its own group, so the refusal and the equality are decided
    /// by the frame's reservation inside a group, under the database lock (see `byte_cap`).
    /// Several queued frames sharing one group stay covered in-process
    /// (`server::writer_fence::meter_tests::disposable_group_and_queued_writes_cannot_oversubscribe`).
    fn a02_byte_cap_is_exact_grouped() {
        run_case("a02-bytes-grouped", |fixture| byte_cap(fixture, "a02g", true));
    }
}

s7_test! {
    /// A02 with caps 0 and 0: the worker's baseline confirms, and reads stay open, but no write
    /// is ever admitted. Every PUT and `/ready` answer 503 `writer_unarchived_budget_exceeded`;
    /// the manual run is still admitted (decision 12a) and frees nothing, because nothing is
    /// unarchived. The database file never grows, R_A stays claimed with no Q_A, and nothing is
    /// deleted.
    fn a02_zero_caps_admit_no_write() {
        run_case("a02-zero", |fixture| {
            let caps = PolicyOptions { max_unarchived_commits: 0, max_unarchived_bytes: 0, ..PolicyOptions::default() };
            let files = fixture.authority_files_with("a02z", &caps)?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, lineage, c0) = (boot.epoch(), boot.lineage().to_owned(), boot.base().sequence);
            let mut a = fixture.spawn_writer("writer-a", files.disposable())?;
            let port = a.wait_listening(soon(30))?;
            // Rule 13: a baseline from the worker.
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let served = fixture.show("show-baseline", &files)?;
            let h_a = served.head.clone().expect("H_A");
            let claimed = AuthorityView { writer_present: true, ..boot.recovering.clone() };
            assert_eq!(served, serving(&claimed, &h_a, &served), "S_A(2,H_A)");
            assert_eq!((h_a.epoch, h_a.sequence), (epoch, c0));
            let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
            let listed = listing(fixture)?;
            let size = database_size(&port)?;
            probe(&port, RequestSpec::get(&vector(ABSENT)), 404, Some("not_found"), epoch)?;
            probe(&port, search(), 200, None, epoch)?;
            for id in [NEW, NEW + 1] {
                probe(&port, put(id), 503, EXCEEDED, epoch)?;
            }
            probe(&port, RequestSpec::get("/ready"), 503, EXCEEDED, epoch)?;
            assert_eq!(database_size(&port)?, size, "no frame was appended");
            probe(&port, RequestSpec::post_empty(RUN), 201, None, epoch)?;
            probe(&port, put(NEW), 503, EXCEEDED, epoch)?;
            probe(&port, RequestSpec::get("/ready"), 503, EXCEEDED, epoch)?;
            assert_eq!(database_size(&port)?, size, "still no frame");
            probe(&port, RequestSpec::get(&vector(NEW)), 404, Some("not_found"), epoch)?;
            let stopped = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
            assert_eq!(named_count(&a.events_after_exit()?, "writer_fenced"), 0);
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A and no Q_A");
            nothing_deleted(fixture, &listed, "A02 zero caps")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B04 at `@1`, the pre-bind claim: a claim is not readiness. A, parked after its claim and
    /// before it binds, is exactly C_A(2) with R_A and no Q_A, and has no listener. The control
    /// transfers the authority to T(H1). Released, A's start refuses before it binds: its archive
    /// policy's ownership check (`configure_then_bind`) finds the authority moved, so A fences
    /// (2, 3), prints the 503 `writer_authority_unavailable` refusal line and exits 1, having
    /// archived nothing. `show` stays T(H1), and R_A stays claimed with no Q_A, until B, from H1,
    /// reaches S_B(3,H_B;H1).
    fn b04_claim_is_not_readiness() {
        run_case("b04-pre-bind", |fixture| {
            let files = fixture.authority_files("b04")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("b04-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            let site = control.wait_attempt(&expected, soon(30))?;
            let parked = control.arm(BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, NonZeroU32::MIN)?;
            control.continue_attempt()?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 1: claimed, with no listener; stdout holds only CONTROL_READY.
            let frames = stdout_frames(&a);
            assert!(matches!(frames.as_slice(), [ready] if ready.starts_with("CONTROL_READY ")), "{frames:?}");
            let claimed = fixture.show("show-claimed", &files)?;
            let c_a = AuthorityView { writer_present: true, revision: claimed.revision.clone(), etag: claimed.etag.clone(), ..boot.recovering.clone() };
            assert_eq!(claimed, c_a, "C_A(2)");
            let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
            assert_eq!((&r_a.nonce, &r_a.base_set_id), (&site.attempt, &h1.set_id), "R_A binds A's nonce and H1");
            // The control transfers the authority: T(H1).
            let transfer = control.prepare_transfer(&claimed)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&claimed, &transfer, &after), Ok(()));
            let t_h1 = transferred_to(&claimed, &h1, &after);
            assert_eq!(after, t_h1, "T(H1)");
            assert_eq!(a.handle().ledger().expect("A's control ledger").summary()["transfer"], "applied");
            let listed = listing(fixture)?;
            // Step 2: released, A refuses its start and never binds. Its ownership monitor starts
            // only after the bind, so the start's own check is the first to see the transfer.
            control.release(&parked, soon(30))?;
            let refused = a.wait_listening(soon(30)).expect_err("A never binds");
            assert_eq!(refusals::reported(&refused), WRITER_AUTHORITY_UNAVAILABLE.expected(), "{refused}");
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            let fenced: Vec<_> = events.iter().filter(|event| event.event == "writer_fenced").collect();
            let [fenced] = fenced.as_slice() else { panic!("one writer_fenced: {fenced:?}") };
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            assert!(fenced.seq < refusal_seq(&a), "writer_fenced precedes the refusal line");
            assert!(!listening(&a), "no listener");
            // Step 3: A archived nothing.
            let archived: Vec<&str> = events
                .iter()
                .map(|event| event.event.as_str())
                .filter(|event| matches!(*event, "writer_archive_initial_base_failed" | "writer_first_head_published" | "cloud_backup_failed" | "writer_archive_baseline_confirmed"))
                .collect();
            assert!(archived.is_empty(), "{archived:?}");
            // After A: T(H1) until B claims, and R_A still claimed with no Q_A.
            assert_eq!(fixture.show("show-after-a", &files)?, t_h1, "T(H1) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            successor(fixture, &files, &t_h1, soon(60))?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B04")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B04 at `@2`, the post-bind worker: a claim is not readiness after the bind either. A
    /// listens while its worker is parked before the first head; its monitor and shutdown are
    /// parked. Before and after the control's transfer to T(H1), data and `/ready` answer 503
    /// `writer_archive_not_ready`: with the monitor parked A still holds ownership, and its latch
    /// is closed. Released, the first archive's own ownership check fences A (2, 3) and the
    /// worker's baseline fails with `writer_authority_unavailable`; every route then answers that
    /// 503 while the shutdown is parked. Unparked, A exits 1 with no first head. `show` stays
    /// T(H1), and R_A stays claimed with no Q_A, until B, from H1, reaches S_B(3,H_B;H1).
    fn b04_post_bind_claim_is_not_readiness() {
        run_case("b04-post-bind", |fixture| {
            let files = fixture.authority_files("b04p")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("b04p-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            let site = control.wait_attempt(&expected, soon(30))?;
            let worker = control.arm(BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, NonZeroU32::new(2).unwrap())?;
            control.continue_attempt()?;
            // Step 1: A listens with its worker parked; park the monitor and the shutdown.
            let port = a.wait_listening(soon(30))?;
            control.wait_arrival(&worker, soon(30))?;
            let claimed = fixture.show("show-claimed", &files)?;
            let c_a = AuthorityView { writer_present: true, revision: claimed.revision.clone(), etag: claimed.etag.clone(), ..boot.recovering.clone() };
            assert_eq!(claimed, c_a, "C_A(2)");
            let r_a = the_claimed_attempt(&files, &lineage, epoch)?;
            assert_eq!((&r_a.nonce, &r_a.base_set_id), (&site.attempt, &h1.set_id), "R_A binds A's nonce and H1");
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            for request in [RequestSpec::get(&vector(ABSENT)), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_archive_not_ready"), epoch)?;
            }
            // Step 2: the control transfers the authority: T(H1). A still serves ownership.
            let transfer = control.prepare_transfer(&claimed)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&claimed, &transfer, &after), Ok(()));
            let t_h1 = transferred_to(&claimed, &h1, &after);
            assert_eq!(after, t_h1, "T(H1)");
            let listed = listing(fixture)?;
            for request in [RequestSpec::get(&vector(ABSENT)), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_archive_not_ready"), epoch)?;
            }
            // Step 3: released, the first archive's own ownership check fences A.
            control.release(&worker, soon(30))?;
            let fenced = a.wait_event(soon(30), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            let failed = a.wait_event(soon(30), "writer_archive_initial_base_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the baseline's failure");
            // Step 4: the fence stops A; its shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            let refused = [RequestSpec::get(&vector(ABSENT)), put(NEW), RequestSpec::get("/ready"), RequestSpec::post_empty(RUN), RequestSpec::get(STATUS)];
            for request in refused {
                probe(&port, request, 503, Some("writer_authority_unavailable"), epoch)?;
            }
            // Step 5: unparked, A exits 1, having published no first head.
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            assert_eq!(named_count(&events, "writer_fenced"), 1);
            for name in ["writer_first_head_published", "writer_archive_baseline_confirmed"] {
                assert_eq!(named_count(&events, name), 0, "{name}");
            }
            assert_eq!(fixture.show("show-after-a", &files)?, t_h1, "T(H1) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            successor(fixture, &files, &t_h1, soon(60))?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B04 post-bind")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B05, where the confirmation's own check refuses: a late first receipt never opens the
    /// latch. A's worker is parked with its first head H_A at the authority; its monitor and
    /// shutdown are parked, and the control transfers the authority to T(H_A). Released, the
    /// worker writes epoch 2's create-only first-head receipt naming H_A (a head E did publish),
    /// and only then revalidates ownership: A fences (2, 3) and its baseline fails with 503
    /// `writer_authority_unavailable`. A never confirms a baseline, refuses every route, and exits
    /// 1 once unparked. It writes no admission record: a first head whose latch never opened is
    /// not an admission. B, from H_A, reaches S_B(3,H_B;H_A).
    fn b05_late_first_receipt_never_opens_the_latch() {
        run_case("b05-late", |fixture| {
            let FirstHeadParked { files, lineage, epoch, nonce, a, mut control, port, parked, s_a, h_a, r_a, listed } = first_head_parked(fixture, "b05l")?;
            // Step 1: park the monitor and the shutdown, then transfer: T(H_A).
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            let transfer = control.prepare_transfer(&s_a)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&s_a, &transfer, &after), Ok(()));
            let t_h_a = transferred_to(&s_a, &h_a, &after);
            assert_eq!(after, t_h_a, "T(H_A)");
            // Step 2: released, the receipt is published before the revalidation fences A.
            control.release(&parked, soon(30))?;
            let published = a.wait_event(soon(15), "writer_first_head_published", |_| true)?;
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            let failed = a.wait_event(soon(15), "writer_archive_initial_base_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(published.seq < fenced.seq && fenced.seq < failed.seq, "receipt, then fence, then failure");
            let receipt = fixture.get_blob(fixture.containers().coord(), &first_head_name(&files, epoch))?;
            let receipt: Value = serde_json::from_slice(&receipt.bytes).expect("the first-head receipt is JSON");
            let bound = (Some(epoch), Some(nonce.as_str()), Some(h_a.set_id.as_str()), Some(h_a.sequence));
            assert_eq!(first_head_binding(&receipt), bound, "the receipt names H_A: {receipt}");
            // Step 3: the fence stops A; its shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            for request in [RequestSpec::get(&vector(ABSENT)), put(NEW), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_authority_unavailable"), epoch)?;
            }
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_first_head_published", 1), ("writer_fenced", 1), ("writer_archive_baseline_confirmed", 0), ("writer_archive_position_unknown", 0), ("writer_admission_published", 0)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            let records = fixture.list_blobs(fixture.containers().coord(), &admission_name(&files, epoch))?;
            assert!(records.is_empty(), "the latch never opened, so no admission record: {records:?}");
            // After A: T(H_A) until B claims, R_A still claimed with no Q_A, and B from H_A.
            assert_eq!(fixture.show("show-after-a", &files)?, t_h_a, "T(H_A) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            successor(fixture, &files, &t_h_a, soon(60))?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B05 late")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B05, where the fence comes first: a fenced writer refuses its first receipt. A's worker is
    /// parked with its first head H_A at the authority; only its shutdown is parked. The control
    /// transfers the authority to T(H_A), and A's monitor fences it (2, 3). Released, the
    /// confirmation's first check finds the fence and refuses before any receipt: the baseline
    /// fails with 503 `writer_authority_unavailable`, and epoch 2 has no first-head receipt and no
    /// admission record. A refuses every route and exits 1 once unparked. B, from H_A, reaches
    /// S_B(3,H_B;H_A).
    fn b05_fenced_writer_refuses_its_first_receipt() {
        run_case("b05-fenced", |fixture| {
            let FirstHeadParked { files, lineage, epoch, nonce: _, a, mut control, port, parked, s_a, h_a, r_a, listed } = first_head_parked(fixture, "b05f")?;
            // Step 1: park the shutdown only; transfer: T(H_A); the monitor fences A.
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            let transfer = control.prepare_transfer(&s_a)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&s_a, &transfer, &after), Ok(()));
            let t_h_a = transferred_to(&s_a, &h_a, &after);
            assert_eq!(after, t_h_a, "T(H_A)");
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            // Step 2: released, the confirmation refuses before any receipt.
            control.release(&parked, soon(30))?;
            let failed = a.wait_event(soon(15), "writer_archive_initial_base_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the baseline's failure");
            let receipts = fixture.list_blobs(fixture.containers().coord(), &first_head_name(&files, epoch))?;
            assert!(receipts.is_empty(), "no first-head receipt at E=2: {receipts:?}");
            // Step 3: the shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            for request in [RequestSpec::get(&vector(ABSENT)), put(NEW), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_authority_unavailable"), epoch)?;
            }
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_first_head_published", 0), ("writer_fenced", 1), ("writer_archive_baseline_confirmed", 0), ("writer_archive_position_unknown", 0), ("writer_admission_published", 0)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            assert!(fixture.list_blobs(fixture.containers().coord(), &first_head_name(&files, epoch))?.is_empty(), "still no receipt");
            let records = fixture.list_blobs(fixture.containers().coord(), &admission_name(&files, epoch))?;
            assert!(records.is_empty(), "no admission record at E=2: {records:?}");
            // After A: T(H_A) until B claims, R_A still claimed with no Q_A, and B from H_A.
            assert_eq!(fixture.show("show-after-a", &files)?, t_h_a, "T(H_A) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            successor(fixture, &files, &t_h_a, soon(60))?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B05 fenced")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B06, a checkpoint: uploaded bytes are not a head. After the worker's baseline H_A and one
    /// PUT, A's monitor and shutdown are parked and an archive trigger starts a checkpoint, which
    /// parks at `after-upload-before-response@1` with its objects uploaded and the head unmoved.
    /// The control transfers the authority to T(H_A). Released, the checkpoint's authorization
    /// fences A (2, 3) and the archive fails with 503 `writer_authority_unavailable` before any
    /// head write: `show` stays T(H_A), every uploaded object stays, and A never reports its
    /// archived position unknown. A refuses every route and exits 1 once unparked. B, from H_A,
    /// reaches S_B(3,H_B;H_A) without A's unarchived write: the accepted tail loss.
    fn b06_uploaded_checkpoint_is_not_a_head() {
        run_case("b06-checkpoint", |fixture| {
            let Baselined { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = worker_baseline(fixture, "b06c")?;
            // Step 1: a frame to archive; arm the upload barrier, park, and trigger a checkpoint.
            probe(&port, put(NEW), 204, None, epoch)?;
            let before = listing(fixture)?;
            let parked = control.arm(BarrierPoint::AfterUploadBeforeResponse, BarrierScope::Attempt, NonZeroU32::MIN)?;
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            control.archive_trigger(soon(15))?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 2: the checkpoint's objects are uploaded and no head moved. Transfer: T(H_A).
            let listed = listing(fixture)?;
            let data = fixture.containers().data().to_owned();
            let uploaded: Vec<&String> = listed.keys().filter(|key| key.0 == data && !before.contains_key(*key)).map(|key| &key.1).collect();
            assert!(!uploaded.is_empty(), "the checkpoint uploaded its objects");
            let current = fixture.show("show-uploaded", &files)?;
            assert_eq!(current, s_a, "still S_A(2,H_A): an upload moves no head");
            let transfer = control.prepare_transfer(&current)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &after), Ok(()));
            let t_h_a = transferred_to(&current, &h_a, &after);
            assert_eq!(after, t_h_a, "T(H_A)");
            // Step 3: released, the checkpoint's authorization fences A before any head write.
            control.release(&parked, soon(30))?;
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            let failed = a.wait_event(soon(15), "cloud_backup_archive_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the archive's failure");
            // Step 4: no head moved, and every uploaded object stays.
            assert_eq!(fixture.show("show-released", &files)?, t_h_a, "still T(H_A)");
            nothing_deleted(fixture, &listed, "B06 checkpoint")?;
            // Step 5: the shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            for request in [RequestSpec::get(&vector(ABSENT)), put(NEW), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_authority_unavailable"), epoch)?;
            }
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_fenced", 1), ("cloud_backup_archive_failed", 1), ("writer_archive_position_unknown", 0)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            // After A: T(H_A) until B claims; B, from H_A, lacks A's unarchived write.
            assert_eq!(fixture.show("show-after-a", &files)?, t_h_a, "T(H_A) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            let b = successor(fixture, &files, &t_h_a, soon(60))?;
            probe(&b.port, RequestSpec::get(&vector(NEW)), 404, Some("not_found"), epoch + 1)?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B06 checkpoint, after B")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B06, a snapshot: uploaded bytes are not a head. After the worker's baseline H_A, A's
    /// monitor and shutdown are parked, and a manual run parks at `after-upload-before-response@1`
    /// with its set record staged and its objects uploaded. The control transfers the authority to
    /// T(H_A). Released, the publication's authorization fences A (2, 3), and the pending run
    /// answers 503 `writer_authority_unavailable`, never 201: the set stays staged with no
    /// manifest, `show` stays T(H_A), and nothing is deleted. A refuses every route and exits 1
    /// once unparked. B, from H_A, reaches S_B(3,H_B;H_A).
    fn b06_uploaded_snapshot_is_not_a_head() {
        run_case("b06-snapshot", |fixture| {
            let Baselined { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = worker_baseline(fixture, "b06s")?;
            // Step 1: arm the upload barrier, park, and leave a manual run pending at it.
            let before = listing(fixture)?;
            let parked = control.arm(BarrierPoint::AfterUploadBeforeResponse, BarrierScope::Attempt, NonZeroU32::MIN)?;
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            let run = port.begin_call(&RequestSpec::post_empty(RUN), soon(60))?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 2: exactly one new set record, staged, and no head moved. Transfer: T(H_A).
            let listed = listing(fixture)?;
            let coord = fixture.containers().coord().to_owned();
            let records: Vec<&String> = listed.keys().filter(|key| key.0 == coord && key.1.ends_with("/record.json") && !before.contains_key(*key)).map(|key| &key.1).collect();
            let [record] = records.as_slice() else { panic!("exactly one new set record: {records:?}") };
            let record = (*record).clone();
            let staged = set_record(fixture, &record)?;
            assert_eq!(staged["state"].as_str(), Some("staging"), "{staged}");
            let manifest = format!("{}manifest.json", record.trim_end_matches("record.json"));
            let data = fixture.containers().data().to_owned();
            assert!(fixture.list_blobs(&data, &manifest)?.is_empty(), "no manifest before the release");
            let current = fixture.show("show-uploaded", &files)?;
            assert_eq!(current, s_a, "still S_A(2,H_A): an upload moves no head");
            let transfer = control.prepare_transfer(&current)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &after), Ok(()));
            let t_h_a = transferred_to(&current, &h_a, &after);
            assert_eq!(after, t_h_a, "T(H_A)");
            // Step 3: released, the publication's authorization fences A; the run never answers 201.
            control.release(&parked, soon(30))?;
            let answered = run.finish(soon(30))?;
            assert_eq!(answer(&answered), expect(503, Some("writer_authority_unavailable"), epoch), "{answered:?}");
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            let failed = a.wait_event(soon(15), "cloud_backup_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the run's failure");
            // Step 4: the set stays staged with no manifest; no head moved; nothing is deleted.
            assert_eq!(set_record(fixture, &record)?, staged, "the staged record is unchanged");
            assert!(fixture.list_blobs(&data, &manifest)?.is_empty(), "no manifest after the release");
            assert_eq!(fixture.show("show-released", &files)?, t_h_a, "still T(H_A)");
            nothing_deleted(fixture, &listed, "B06 snapshot")?;
            // Step 5: the shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            for request in [RequestSpec::get(&vector(ABSENT)), put(NEW), RequestSpec::get("/ready")] {
                probe(&port, request, 503, Some("writer_authority_unavailable"), epoch)?;
            }
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_fenced", 1), ("cloud_backup_failed", 1), ("writer_archive_position_unknown", 0)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            // After A: T(H_A) until B claims, and B from H_A.
            assert_eq!(fixture.show("show-after-a", &files)?, t_h_a, "T(H_A) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A, stage claimed, no Q_A");
            successor(fixture, &files, &t_h_a, soon(60))?;
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "B leaves R_A as it was");
            nothing_deleted(fixture, &listed, "B06 snapshot, after B")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B07: new request admission obeys the fence. After the worker's baseline H_A, A's monitor
    /// and shutdown are parked, and a PUT parks at `before-new-write-admission@1` on its own
    /// request, authorized but not yet admitted by the writer. The control transfers the
    /// authority to T(H_A), and the unparked monitor fences A (2, 3). Released, the writer's
    /// admission refuses the PUT with 503 `writer_authority_unavailable`: no frame is appended,
    /// and the read of its ID is refused too. Once A exits 1, a scratch copy of its database lacks
    /// the write and is still at C0, R_A is unchanged with no new claim, and B, from H_A, reaches
    /// S_B(3,H_B;H_A) without the write.
    fn b07_new_write_admission_obeys_the_fence() {
        run_case("b07", |fixture| {
            let Baselined { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = worker_baseline(fixture, "b07")?;
            let c0 = h_a.sequence;
            // Step 1: A's file before the write; park the monitor and the shutdown.
            let size = database_size(&port)?;
            let listed = listing(fixture)?;
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            // Step 2: the PUT parks, authorized, before the writer's admission.
            let request = port.next_request_id()?;
            let parked = control.arm(BarrierPoint::BeforeNewWriteAdmission, BarrierScope::Request(request), NonZeroU32::MIN)?;
            let pending = port.begin_call(&put(NEW), soon(60))?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 3: T(H_A); the unparked monitor fences A.
            let transfer = control.prepare_transfer(&s_a)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&s_a, &transfer, &after), Ok(()));
            let t_h_a = transferred_to(&s_a, &h_a, &after);
            assert_eq!(after, t_h_a, "T(H_A)");
            control.unpark(ParkTask::Monitor)?;
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
            let observed = (fenced.fields["local_epoch"].as_u64(), fenced.fields["observed_epoch"].as_u64());
            assert_eq!(observed, (Some(epoch), Some(epoch + 1)), "{}", fenced.fields);
            // Step 4: released, the writer's admission refuses the PUT.
            control.release(&parked, soon(30))?;
            let answered = pending.finish(soon(30))?;
            assert_eq!(answer(&answered), expect(503, Some("writer_authority_unavailable"), epoch), "{answered:?}");
            // Step 5: no frame was appended, and the write is not readable.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            assert_eq!(database_size(&port)?, size, "no frame was appended");
            probe(&port, RequestSpec::get(&vector(NEW)), 503, Some("writer_authority_unavailable"), epoch)?;
            // Step 6: A exits 1; its copy lacks the write; B, from H_A, lacks it too.
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            assert_eq!(named_count(&events, "writer_fenced"), 1);
            let copy = fixture.attempt_copy(&files, &r_a, "a.vlite")?;
            assert!(copy.record(NEW)?.is_none(), "A's copy lacks the write");
            assert_eq!(copy.revision(NEW)?, None, "A's copy never put the write's ID");
            assert_eq!(copy.sequence()?, c0, "A's copy is still at C0");
            let log = copy.log_after(c0)?;
            assert_eq!((log.base_sequence, log.last_sequence, log.head_sequence), (c0, c0, c0), "no commit after C0");
            assert_eq!(fixture.show("show-after-a", &files)?, t_h_a, "T(H_A) until B claims");
            assert_eq!(the_claimed_attempt(&files, &lineage, epoch)?, r_a, "R_A unchanged, and no new claim at E=2");
            let b = successor(fixture, &files, &t_h_a, soon(60))?;
            probe(&b.port, RequestSpec::get(&vector(NEW)), 404, Some("not_found"), epoch + 1)?;
            nothing_deleted(fixture, &listed, "B07")?;
            Ok(())
        });
    }
}

s7_test! {
    /// B08: the commit-check residual answers an unknown outcome. The PUT parks at
    /// `after-commit-check-before-local-mutation@1`, without group commit, so the direct leg runs
    /// (see `commit_residual`).
    fn b08_commit_check_residual_answers_outcome_unknown() {
        run_case("b08", |fixture| commit_residual(fixture, "b08", BarrierPoint::AfterCommitCheckBeforeLocalMutation));
    }
}

s7_test! {
    /// B09: the flush residual answers an unknown outcome. With `--durability full`, the PUT
    /// parks at `before-local-flush@1`, which `Meter::admit` reaches after the frame's
    /// reservation and before its append and sync (see `commit_residual`).
    fn b09_flush_residual_answers_outcome_unknown() {
        run_case("b09", |fixture| commit_residual(fixture, "b09", BarrierPoint::BeforeLocalFlush));
    }
}

s7_test! {
    fn registered_tests_match_the_static_expectation() {
        let mut expected = EXPECTED_TESTS.to_vec();
        expected.sort_unstable();
        assert_eq!(expected, EXPECTED_TESTS, "EXPECTED_TESTS stays sorted");
        assert_eq!(registered_tests(false), EXPECTED_TESTS, "every registered test is expected");
        assert_eq!(registered_tests(true), EXPECTED_TESTS, "every registered test is ignored");
    }
}
