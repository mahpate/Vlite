//! DD-009 S7a and S7b: the two-process Azurite harness infrastructure and its
//! self-tests (coordinator decision 29, amending decision 22(g)). S7a is the
//! support layer, the fixture and the CI lane. S7b wires S2d's control
//! client (D2): spawn with `VLITE_HA_CONTROL`, `CONTROL_READY` and token
//! authentication, the go gate, bounded `wait-attempt` timeouts, a startup
//! refusal before any announcement surfacing through the client, and the
//! control journal captured into evidence. `arm`, `continue` and `release`
//! run end to end first in R02.
//!
//! The rows start from an authentic bootstrap (`bootstrap`): a seed
//! publication at E=1, taken to R(E) by the binary's own
//! `authority prepare-transfer`. Scenario rows (section 2) land here only
//! once their D0-D8 dependencies have landed: R02, R01, R03, N01, B01, B02, B03,
//! B10, C01, B11, F01 and F02, all twelve of S7a's. A01, A02 and B04-B09 are
//! S3's (`ha_disposable_writer_admission`). Rows whose restore must replay, and
//! rows whose B reads the seed records, start from the seeded base at E=3
//! (`seeding`).
//!
//! Every test is ignored. Run them on Linux against a loopback Azurite 3.38.0
//! Blob endpoint:
//!
//! ```text
//! VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:10000/devstoreaccount1 \
//!   cargo test --locked --features server,ha-fault-barriers \
//!   --test ha_disposable_writer_azurite -- --ignored --test-threads=1
//! ```
#![cfg(all(unix, feature = "server", feature = "ha-fault-barriers"))]

#[path = "support/ha_disposable_writer/mod.rs"]
mod ha_disposable_writer;

use ha_disposable_writer::blob::{
    self, BlobClient, BlobItem, BlobObject, BlobReader, CallFailure, CallResult, ContainerApi,
    ContainerPair, ListPage, ListQuery,
};
use ha_disposable_writer::bootstrap::{self, AuthorityView, Phase, SeedReceipt, Transfer};
use ha_disposable_writer::capability::{Capability, RunId};
use ha_disposable_writer::capacity;
use ha_disposable_writer::capture::{self, Capture, LogEvent, LogMiss};
use ha_disposable_writer::control::{
    self, Arrival, BarrierPoint, BarrierScope, Control, Injection, ParkState, ParkTask, Parked,
    StorageFullPhase,
};
use ha_disposable_writer::endpoint::{self, DEVELOPMENT_KEY, ENDPOINT_VAR, Emulator, KEY_VAR};
use ha_disposable_writer::evidence::SecretSet;
use ha_disposable_writer::fixture::{
    self, ArtifactDir, Fixture, FixtureOptions, Roster, WriterProfile, run_case,
};
use ha_disposable_writer::frames::{
    self, Announcements, AttemptExpectation, Frame, FrameReader, JournalEvent, Ring, StdoutEvent,
    StdoutProtocol, Stream,
};
use ha_disposable_writer::ha_control;
use ha_disposable_writer::http::{DataPort, HttpObservation, Method, RequestCounter, RequestSpec};
use ha_disposable_writer::image_root;
use ha_disposable_writer::process::{
    self, Observed, Termination, WatchFailure, WriterProcess, WriterSpec,
};
use ha_disposable_writer::refusals::{
    self, ROW_REFUSALS, WRITER_AUTHORITY_CLAIMED, WRITER_AUTHORITY_CONFLICT,
    WRITER_IMAGE_ATTEMPT_EXISTS, WRITER_IMAGE_BASE_MISSING, WRITER_IMAGE_SPACE_INSUFFICIENT,
};
use ha_disposable_writer::seeding::{self, Seeded};
use ha_disposable_writer::successor::{self, SuccessorProbes};
use ha_disposable_writer::watchdog::Watchdog;
use ha_disposable_writer::{HarnessError, HarnessResult, Kind, registered_tests, s7_test};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CString, OsStr, OsString};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use vlite::server::{AttemptClaim, AttemptOutcome, AttemptView, WriterAuthority};

/// Every registered test of this target, sorted. A row lands by adding its
/// test here, so a cfg'd-out, renamed or unignored test fails the run.
const EXPECTED_TESTS: [&str; 97] = [
    "a_private_copy_of_h1_serves_a_legacy_writer_that_never_creates",
    "a_request_paused_at_its_barrier_lets_calls_pass_beside_it_and_keeps_its_id",
    "announced_attempt_parses_into_an_exact_site",
    "archive_trigger_waits_for_its_consumption_at_the_attempt_site",
    "b01_a_lost_head_cas_never_moves_the_transferred_record",
    "b01_reverse_a_stale_transfer_is_refused_without_a_cas",
    "b01_reverse_the_won_head_is_the_transferred_base",
    "b02_a_final_checked_put_may_ack_after_the_transfer",
    "b03_a_transfer_refuses_a_restored_claim",
    "b10_a_late_backup_state_write_stays_private",
    "b11_a_replay_crash_is_kept_not_resumed",
    "barrier_arming_checks_scope_and_order_before_sending",
    "blob_listing_xml_parses_strictly_with_entities_and_markers",
    "blob_reader_lists_and_gets_only_the_fixtures_own_containers",
    "blob_reader_refuses_short_bodies_partial_lists_and_stuck_markers",
    "bootstrap_checks_refuse_any_single_field_mismatch",
    "c01_a_crash_before_the_claim_is_kept_not_resumed",
    "capability_file_is_create_new_0600_with_a_fresh_token_and_valid_run_id",
    "capability_file_is_removed_at_finish",
    "capability_token_never_reaches_argv_logs_or_artifacts",
    "capacity_documents_hold_the_servers_rules_and_the_31b_bounds",
    "capacity_file_is_generated_from_the_probe_of_the_exact_binary",
    "capacity_probe_measurements_parse_strictly",
    "capacity_probe_must_agree_with_the_harness_own_observations",
    "cleanup_never_lists_or_deletes_unrelated_containers",
    "container_create_expects_201_and_cleanup_expects_202_or_404",
    "container_roster_is_persisted_before_the_second_create",
    "containers_are_a_fresh_dns_valid_pair_with_a_short_random_id",
    "control_journal_is_captured_into_evidence",
    "control_ready_frames_parse_strictly",
    "control_ready_is_recognized_anywhere_in_stdout_once_per_child",
    "control_session_spawns_with_only_the_capability_path_and_control_ready_first",
    "control_token_authenticates_and_a_wrong_token_or_run_is_refused",
    "control_transfer_is_conditioned_one_shot_and_read_back",
    "data_port_calls_are_serialized_and_request_ids_tracked",
    "data_port_calls_beside_a_pending_request_only_after_its_arrival",
    "data_port_requests_encode_each_method_with_and_without_a_json_body",
    "data_port_sends_every_method_with_a_json_body_or_none",
    "disposable_starts_take_their_roots_generated_capacity_file",
    "drop_during_panic_neither_panics_nor_blocks",
    "endpoint_gate_accepts_the_configured_loopback_emulator",
    "endpoint_gate_reads_no_cloud_credentials",
    "endpoint_gate_refuses_a_non_development_account",
    "endpoint_gate_refuses_a_non_emulator_key",
    "endpoint_gate_refuses_a_non_loopback_endpoint",
    "endpoint_gate_refuses_an_absent_endpoint",
    "f01_a_download_storage_full_refuses_507_at_intent",
    "f02_a_replay_storage_full_refuses_507_at_intent",
    "failure_retains_the_tree_outside_the_checkout_with_a_container_manifest",
    "final_secret_scan_covers_every_retained_file_with_or_without_an_artifact",
    "finish_kills_a_child_parked_at_an_outstanding_barrier",
    "forced_second_create_failure_cleans_up_the_first",
    "frame_reader_is_bounded_and_ring_reports_truncation",
    "go_gate_holds_startup_until_go_and_go_is_one_shot",
    "guard_is_installed_immediately_after_spawn",
    "head_responses_end_at_their_headers_and_never_wait_for_a_body",
    "image_root_tree_keeps_every_name_and_witness_byte_and_refuses_links",
    "journal_reads_find_commands_rechecks_and_consumed_triggers",
    "listening_frames_parse_and_validate_a_loopback_port",
    "log_events_are_kept_in_order_bounded_and_complete_only_after_exit",
    "n01_an_occupied_attempt_is_refused_and_kept",
    "operator_stdout_bytes_are_kept_exactly_as_printed",
    "outer_watchdog_terminates_and_reaps",
    "packaging_fails_closed_when_the_scan_cannot_be_demonstrated",
    "packaging_removes_capability_and_key_files",
    "park_states_are_decided_from_the_journal_alone",
    "parks_hold_the_monitor_and_shutdown_until_unparked",
    "parks_settle_a_raced_entry_and_a_lost_reply_through_the_journal",
    "r01_same_e_contenders_a_released_first",
    "r01_same_e_contenders_b_released_first",
    "r02_an_already_claimed_start_is_refused_before_it_allocates",
    "r03_a_second_transfer_refuses_both_prepared_claims",
    "reap_is_bounded_term_then_kill",
    "refusal_before_announce_surfaces_through_the_client",
    "registered_tests_match_the_static_expectation",
    "row_refusals_match_the_servers_refusal_lines",
    "scratch_copy_of_an_attempt_waits_for_every_writer_on_its_root",
    "secret_bearing_names_never_reach_diagnostics_or_stderr",
    "secret_scan_demonstrably_runs_and_finds_planted_secrets",
    "seed_publication_prints_its_staged_receipt_and_show_reads_it_back",
    "seeded_bootstrap_freezes_two_archived_checkpoints_as_the_base",
    "seeding_checks_refuse_any_single_field_mismatch",
    "setup_failures_and_panics_retain_evidence_through_the_fixture_guard",
    "spawns_the_real_server_as_a_plain_local_legacy_writer",
    "startup_refusal_lines_parse_strictly",
    "stderr_capture_validates_journal_frames_and_keeps_one_refusal",
    "stdout_and_stderr_drain_on_separate_threads",
    "stdout_protocol_holds_for_each_childs_whole_stream",
    "storage_full_events_match_the_injection_exactly",
    "success_removes_only_the_owned_tree",
    "successor_oracles_are_exact",
    "successor_starts_at_the_next_epoch_from_the_frozen_base",
    "terminate_and_kill_reap_and_record_the_exit_status",
    "uncertain_container_creates_are_retained_and_never_deleted",
    "unwatched_children_are_reaped_inline_within_a_bound",
    "verification_never_reaps_and_a_foreign_reap_is_never_signalled",
    "wait_attempt_is_bounded_and_times_out_without_an_announcement",
];

const CI_ENDPOINT: &str = "http://127.0.0.1:10000/devstoreaccount1";

fn soon(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds)
}

/// Whether `pid` is no longer an unreaped child of this process. It only
/// observes (`WNOWAIT`): it never reaps or signals, so it never competes
/// with the child's owner.
fn reaped(pid: u32) -> bool {
    process::observe_child(pid).expect("observe the child") == Observed::NotAChild
}

/// Asserts that the harness reaped `pid`. A child it failed to reap is
/// killed through its owning cell before the assertion fails, so a failure
/// leaks no process and nothing reaps or signals beside the owner.
fn assert_reaped(pid: u32, what: &str) {
    if reaped(pid) {
        return;
    }
    if let Some(owner) = process::owner_of(pid) {
        let _ = owner.kill(Duration::from_secs(10));
    }
    panic!("{what}: pid {pid} is still an unreaped child");
}

/// Runs the gate over a synthetic environment and records every name read.
fn gate_with(
    endpoint: Option<&str>,
    key: Option<&str>,
) -> (HarnessResult<Emulator>, Vec<&'static str>) {
    let mut read = Vec::new();
    let result = endpoint::gate(&mut |name| {
        read.push(name);
        match name {
            ENDPOINT_VAR => endpoint.map(OsString::from),
            KEY_VAR => key.map(OsString::from),
            _ => None,
        }
    });
    (result, read)
}

fn legacy(fixture: &Fixture, name: &str) -> WriterSpec {
    WriterSpec::legacy_local(&fixture.root().join(format!("{name}.vlite")))
}

/// A test-owned directory outside the checkout; the test removes it.
fn scratch(label: &str) -> PathBuf {
    let id = ContainerPair::fresh().unwrap().id().to_owned();
    let dir = std::env::temp_dir().join(format!("dd009-s7-test-{label}-{id}"));
    std::fs::create_dir(&dir).unwrap();
    dir
}

fn artifacts_at(dir: &Path) -> FixtureOptions {
    FixtureOptions {
        artifact_dir: ArtifactDir::At(dir.to_path_buf()),
        ..FixtureOptions::default()
    }
}

fn no_artifacts() -> FixtureOptions {
    FixtureOptions {
        artifact_dir: ArtifactDir::Disabled,
        ..FixtureOptions::default()
    }
}

/// Every regular file below `root`, never following a symlink.
fn files(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The names in `dir`, sorted.
fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// The argv of the live child `pid`, as the kernel holds it.
fn argv_of(pid: u32) -> Vec<OsString> {
    let cmdline = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    let args = cmdline.strip_suffix(&[0]).expect("a NUL-terminated argv");
    args.split(|byte| *byte == 0)
        .map(|arg| OsStr::from_bytes(arg).to_owned())
        .collect()
}

fn stdout(text: &str) -> Frame {
    Frame {
        stream: Stream::Stdout,
        seq: 1,
        text: text.to_owned(),
        truncated: false,
        terminated: true,
    }
}

fn address(text: &str) -> SocketAddr {
    text.parse().unwrap()
}

/// A legacy writer with a fresh capability, held at its go gate, and its
/// control client.
fn controlled(
    fixture: &mut Fixture,
    label: &str,
) -> HarnessResult<(Capability, WriterProcess, Control)> {
    let capability = fixture.capability(label)?;
    let spec = legacy(fixture, label).control(&capability);
    let mut writer = fixture.spawn_writer(label, spec)?;
    let control = writer.wait_control(soon(30))?;
    Ok((capability, writer, control))
}

/// A raw client on `control`'s port, for commands the harness never sends.
fn raw_client(control: &Control, run: &RunId, token: String) -> ha_control::Client {
    ha_control::Client::new(
        control.port(),
        run.as_str().to_owned(),
        token,
        Duration::from_secs(10),
    )
    .unwrap()
}

/// The server's refusal code.
fn remote_code<T>(result: Result<T, ha_control::Error>) -> String {
    match result {
        Err(ha_control::Error::Remote { code, .. }) => code,
        Err(other) => panic!("expected a server refusal, got {other}"),
        Ok(_) => panic!("expected a server refusal; the command succeeded"),
    }
}

/// How many `event` journal frames name command `op`.
fn count(events: &[JournalEvent], event: &str, op: &str) -> usize {
    events
        .iter()
        .filter(|journal| journal.event == event && journal.command["op"] == op)
        .count()
}

fn holds_token(bytes: &[u8], token: &str) -> bool {
    bytes
        .windows(token.len())
        .any(|window| window.eq_ignore_ascii_case(token.as_bytes()))
}

fn no_attempt() -> AttemptExpectation {
    AttemptExpectation {
        tenant: "s7-none".into(),
        epoch: 1,
    }
}

/// Faults injected into the fixture's container calls; everything else
/// reaches the emulator.
#[derive(Clone, Default)]
struct Faults {
    /// The real PUT of this name is sent and answered, and its answer is lost.
    lose_create_answer: Option<String>,
    /// The create of this name fails before anything is sent.
    refuse_create: Option<String>,
    /// Every delete fails before anything is sent.
    refuse_deletes: bool,
}

struct Faulty {
    inner: BlobClient,
    faults: Faults,
}

impl ContainerApi for Faulty {
    fn create(&self, name: &str, deadline: Instant) -> CallResult {
        if self.faults.refuse_create.as_deref() == Some(name) {
            return Err(CallFailure {
                sent: false,
                error: HarnessError::new(
                    Kind::Injected,
                    format!("S7 self-test: PUT {name} failed before anything was sent"),
                ),
            });
        }
        let status = self.inner.create(name, deadline)?;
        if self.faults.lose_create_answer.as_deref() == Some(name) {
            return Err(CallFailure {
                sent: true,
                error: HarnessError::new(
                    Kind::Injected,
                    format!("S7 self-test: the {status} answer to PUT {name} was lost"),
                ),
            });
        }
        Ok(status)
    }

    fn delete(&self, name: &str, deadline: Instant) -> CallResult {
        if self.faults.refuse_deletes {
            return Err(CallFailure {
                sent: false,
                error: HarnessError::new(
                    Kind::Injected,
                    format!("S7 self-test: DELETE {name} failed before anything was sent"),
                ),
            });
        }
        self.inner.delete(name, deadline)
    }
}

/// Wraps the fixture's client in `faults`, keeping a clone of it, and so its
/// request journal, in `seen`.
fn faulty(
    faults: Faults,
    seen: &Arc<Mutex<Option<BlobClient>>>,
) -> Option<Box<fixture::ContainerWrapper>> {
    let seen = seen.clone();
    Some(Box::new(
        move |client: BlobClient| -> Box<dyn ContainerApi + Send> {
            *seen.lock().unwrap() = Some(client.clone());
            Box::new(Faulty {
                inner: client,
                faults,
            })
        },
    ))
}

/// The requests a fixture's client sent, by verb and container.
fn sent_requests(seen: &Arc<Mutex<Option<BlobClient>>>) -> Vec<String> {
    seen.lock()
        .unwrap()
        .as_ref()
        .expect("the fixture's client")
        .journal()
}

fn request(verb: &str, name: &str) -> String {
    format!("{verb} /devstoreaccount1/{name}?restype=container")
}

fn container_states(path: &Path) -> Vec<String> {
    read_json(path)["containers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["state"].as_str().unwrap().to_owned())
        .collect()
}

/// Writes a secret into the retained tree when cleanup deletes a container,
/// as a log flushed after the first scan would; the delete then proceeds.
struct PlantOnDelete {
    inner: BlobClient,
    path: PathBuf,
}

impl ContainerApi for PlantOnDelete {
    fn create(&self, name: &str, deadline: Instant) -> CallResult {
        self.inner.create(name, deadline)
    }

    fn delete(&self, name: &str, deadline: Instant) -> CallResult {
        std::fs::write(&self.path, format!("late {DEVELOPMENT_KEY}"))
            .expect("plant the late secret");
        self.inner.delete(name, deadline)
    }
}

/// Refuses every delete with an error that echoes the canary token, as an
/// emulator echoing a secret would; creates reach the emulator.
struct EchoOnDelete {
    inner: BlobClient,
    token: Arc<Mutex<String>>,
}

impl ContainerApi for EchoOnDelete {
    fn create(&self, name: &str, deadline: Instant) -> CallResult {
        self.inner.create(name, deadline)
    }

    fn delete(&self, name: &str, _deadline: Instant) -> CallResult {
        Err(CallFailure {
            sent: false,
            error: HarnessError::new(
                Kind::Injected,
                format!(
                    "S7 canary: deleting {name} echoed {}",
                    self.token.lock().unwrap()
                ),
            ),
        })
    }
}

/// Blocks until child `pid` has exited, without reaping it.
fn wait_zombie(pid: u32) {
    loop {
        // SAFETY: an all-zero siginfo_t is a valid output buffer.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: WNOWAIT leaves the child unreaped for its owner.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            return;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(error.kind(), std::io::ErrorKind::Interrupted, "{error}");
    }
}

/// Selects the F2 canary child: `<mode>:<report file>`.
const CANARY_VAR: &str = "VLITE_HA_S7_CANARY";
const CANARY_TEST: &str = "secret_bearing_names_never_reach_diagnostics_or_stderr";

/// The F2 canary, run as a child process so its whole stdout and stderr can
/// be checked. A capability token sits in a file name (`file`), a directory
/// name (`dir`), or a container cleanup error added after the manifest
/// (`late`), and fixtures fail through every path that returns or prints a
/// diagnostic. It asserts the token is absent from every returned
/// diagnostic, then reports the token and the retained roots.
struct Canary {
    mode: String,
    token: Arc<Mutex<String>>,
    needles: Vec<(String, Vec<u8>)>,
    roots: Vec<PathBuf>,
    pairs: Vec<ContainerPair>,
}

impl Canary {
    fn options(&self) -> FixtureOptions {
        let mut options = no_artifacts();
        if self.mode == "late" {
            let token = self.token.clone();
            options.container_api = Some(Box::new(
                move |client: BlobClient| -> Box<dyn ContainerApi + Send> {
                    Box::new(EchoOnDelete {
                        inner: client,
                        token,
                    })
                },
            ));
        }
        options
    }

    fn token(&self) -> String {
        self.token.lock().unwrap().clone()
    }

    /// Makes the token one of `fixture`'s secrets and plants it.
    fn prepare(&mut self, fixture: &mut Fixture) {
        if self.needles.is_empty() {
            let capability = fixture.capability("canary").unwrap();
            *self.token.lock().unwrap() = capability.token_hex();
            self.needles = capability.needles();
        } else {
            for (label, bytes) in &self.needles {
                fixture.add_secret(label, bytes.clone());
            }
        }
        self.roots.push(fixture.root().to_path_buf());
        self.pairs.push(fixture.containers().clone());
        let token = self.token();
        let logs = fixture.root().join("logs");
        match self.mode.as_str() {
            "file" => std::fs::write(logs.join(format!("{token}.log")), b"clean").unwrap(),
            "dir" => {
                std::fs::create_dir(logs.join(&token)).unwrap();
                std::fs::write(logs.join(&token).join("clean.log"), b"clean").unwrap();
            }
            _ => {}
        }
    }

    /// The token is absent from `text`, which shows it was withheld or redacted.
    fn check(&self, text: &str, what: &str) {
        assert!(
            !holds_token(text.as_bytes(), &self.token()),
            "the canary token reached {what}"
        );
        let marker = if self.mode == "late" {
            "<redacted control token"
        } else {
            "the name is withheld"
        };
        assert!(text.contains(marker), "{what} lacks {marker:?}: {text}");
    }

    fn run(spec: &str) {
        let (mode, report) = spec.split_once(':').expect("<mode>:<report file>");
        let mut canary = Canary {
            mode: mode.to_owned(),
            token: Arc::default(),
            needles: Vec::new(),
            roots: Vec::new(),
            pairs: Vec::new(),
        };
        // Fail, then print the description as a case would.
        let mut fixture = Fixture::with_options("canary-fail", canary.options()).unwrap();
        canary.prepare(&mut fixture);
        let retained = fixture.fail("S7 canary: a deliberate failure");
        assert!(
            retained.scan.is_none(),
            "the scan refused the planted secret"
        );
        let returned = format!(
            "{}\n{}\n{}",
            retained.reason,
            retained.problems.join("\n"),
            retained.describe()
        );
        canary.check(&returned, "a returned diagnostic");
        eprintln!("{}", retained.describe());
        if canary.mode != "late" {
            // The scan's own error withholds the name, before any later redaction.
            let mut secrets = SecretSet::default();
            for (label, bytes) in &canary.needles {
                secrets.add(label.clone(), bytes.clone());
            }
            let error = secrets
                .scan_tree(&retained.root)
                .expect_err("the planted name fails the scan");
            canary.check(error.message(), "the scan's own error");
            // run_case: a case that fails, and one that panics, print their diagnostics.
            let failing = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_case("canary-error", |fixture| {
                    canary.prepare(fixture);
                    // The error, and so the case's reason, names the token.
                    Err(HarnessError::new(
                        Kind::Injected,
                        format!("S7 canary: a deliberate error naming {}", canary.token()),
                    ))
                })
            }));
            let message = failing
                .expect_err("run_case fails the case")
                .downcast_ref::<String>()
                .cloned()
                .unwrap();
            canary.check(&message, "run_case's failure");
            let panicking = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_case("canary-panic", |fixture| {
                    canary.prepare(fixture);
                    panic!("S7 canary: a deliberate panic");
                })
            }));
            assert!(panicking.is_err());
        }
        // A fixture dropped unfinished prints its note.
        let mut dropped = Fixture::with_options("canary-drop", canary.options()).unwrap();
        canary.prepare(&mut dropped);
        drop(dropped);
        // Containers whose deletes the canary refused.
        let client = BlobClient::new(&endpoint::gate_from_env().unwrap());
        for pair in &canary.pairs {
            for name in pair.names() {
                assert!(
                    matches!(client.delete(name, soon(10)).unwrap(), 202 | 404),
                    "{name}"
                );
            }
        }
        let mut lines = vec![canary.token()];
        lines.extend(canary.roots.iter().map(|root| root.display().to_string()));
        std::fs::write(report, lines.join("\n")).unwrap();
    }
}

// 1. Endpoint gate.

s7_test! {
    fn endpoint_gate_refuses_an_absent_endpoint() {
        for endpoint in [None, Some(""), Some("   ")] {
            let (result, _) = gate_with(endpoint, None);
            let error = result.expect_err("an absent or empty endpoint must refuse");
            assert_eq!(error.kind(), Kind::Gate, "{error}");
            assert!(error.message().contains(ENDPOINT_VAR), "{error}");
        }
        let error = gate_with(None, None).0.unwrap_err();
        assert!(
            error.message().contains("refusing instead of skipping"),
            "an ignored test that was selected must fail, never skip: {error}"
        );
    }
}

s7_test! {
    fn endpoint_gate_refuses_a_non_loopback_endpoint() {
        for refused in [
            "http://10.1.2.3:10000/devstoreaccount1",
            "http://192.168.1.20:10000/devstoreaccount1",
            "http://0.0.0.0:10000/devstoreaccount1",
            "http://[2001:db8::1]:10000/devstoreaccount1",
            "http://localhost:10000/devstoreaccount1",
            "http://devstoreaccount1.blob.core.windows.net/devstoreaccount1",
            "https://127.0.0.1:10000/devstoreaccount1",
            "ftp://127.0.0.1:10000/devstoreaccount1",
            "http://user@127.0.0.1:10000/devstoreaccount1",
            "http://127.0.0.1:0/devstoreaccount1",
        ] {
            let error = gate_with(Some(refused), None).0.expect_err(refused);
            assert_eq!(error.kind(), Kind::Gate, "{refused}: {error}");
            assert!(error.message().contains(ENDPOINT_VAR), "{refused}: {error}");
        }
        // Positive controls: loopback literals pass and are normalized.
        for (accepted, normalized) in [
            (CI_ENDPOINT, CI_ENDPOINT),
            ("http://127.0.0.1:10000/devstoreaccount1/", CI_ENDPOINT),
            ("http://127.0.0.2:10117/devstoreaccount1", "http://127.0.0.2:10117/devstoreaccount1"),
            ("http://[::1]:10000/devstoreaccount1", "http://[::1]:10000/devstoreaccount1"),
        ] {
            let emulator = gate_with(Some(accepted), None)
                .0
                .unwrap_or_else(|error| panic!("{accepted}: {error}"));
            assert_eq!(emulator.endpoint(), normalized);
            assert!(emulator.address().ip().is_loopback());
        }
    }
}

s7_test! {
    fn endpoint_gate_refuses_a_non_development_account() {
        for refused in [
            "http://127.0.0.1:10000/otheraccount",
            "http://127.0.0.1:10000/DevStoreAccount1",
            "http://127.0.0.1:10000/devstoreaccount2",
            "http://127.0.0.1:10000",
            "http://127.0.0.1:10000/",
            "http://127.0.0.1:10000/devstoreaccount1/container",
            "http://127.0.0.1:10000//devstoreaccount1",
            "http://127.0.0.1:10000/devstoreaccount1?comp=list",
        ] {
            let error = gate_with(Some(refused), None).0.expect_err(refused);
            assert_eq!(error.kind(), Kind::Gate, "{refused}: {error}");
            assert!(
                error.message().contains("devstoreaccount1") || error.message().contains("query"),
                "{refused}: {error}"
            );
        }
    }
}

s7_test! {
    fn endpoint_gate_refuses_a_non_emulator_key() {
        let other = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA==";
        let altered = DEVELOPMENT_KEY.replace("GMGw==", "GMGx==");
        for key in [other, "", altered.as_str()] {
            let error = gate_with(Some(CI_ENDPOINT), Some(key)).0.expect_err("a non-emulator key must refuse");
            assert_eq!(error.kind(), Kind::Gate, "{error}");
            assert!(error.message().contains(KEY_VAR), "{error}");
            assert!(key.is_empty() || !error.message().contains(key), "the refusal must not echo the key");
        }
        for key in [DEVELOPMENT_KEY.to_owned(), format!("  {DEVELOPMENT_KEY}\n")] {
            let emulator = gate_with(Some(CI_ENDPOINT), Some(&key)).0.unwrap();
            assert_eq!(emulator.key().len(), 64);
        }
        assert_eq!(gate_with(Some(CI_ENDPOINT), None).0.unwrap().key().len(), 64);
    }
}

s7_test! {
    fn endpoint_gate_reads_no_cloud_credentials() {
        let (result, read) = gate_with(Some(CI_ENDPOINT), None);
        result.unwrap();
        assert_eq!(read, [ENDPOINT_VAR, KEY_VAR], "the gate reads only the emulator variables");
        // A spawned writer inherits no cloud identity, emulator or VLITE setting either.
        let inherited: Vec<(OsString, OsString)> = [
            ("PATH", "/usr/bin"),
            ("HOME", "/home/s7"),
            ("AZURE_STORAGE_KEY", "x"),
            ("AZURE_STORAGE_CONNECTION_STRING", "x"),
            ("AZURE_CLIENT_ID", "x"),
            ("AZURE_CLIENT_SECRET", "x"),
            ("IDENTITY_ENDPOINT", "http://169.254.169.254"),
            ("IDENTITY_HEADER", "x"),
            ("MSI_ENDPOINT", "x"),
            ("MSI_SECRET", "x"),
            ("AZURITE_ACCOUNTS", "x"),
            ("VLITE_ADMIN_DIR", "/admin"),
            ("VLITE_HA_CONTROL", "/capability"),
            ("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", "/key"),
            ("VLITE_AZURITE_ACCOUNT_KEY", "x"),
            ("VLITE_HA_S7_EVIDENCE_DIR", "/evidence"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .into();
        let command = WriterSpec::legacy_local(Path::new("/tmp/s7.vlite"))
            .command_with_env(Path::new("/"), inherited.clone());
        let envs: HashMap<OsString, Option<OsString>> = command
            .get_envs()
            .map(|(name, value)| (name.to_owned(), value.map(OsStr::to_owned)))
            .collect();
        for (name, _) in &inherited {
            if matches!(name.to_str(), Some("PATH" | "HOME")) {
                assert!(!envs.contains_key(name), "{name:?} is ordinary and kept");
            } else {
                assert_eq!(envs.get(name), Some(&None), "{name:?} must be removed");
            }
        }
    }
}

s7_test! {
    fn endpoint_gate_accepts_the_configured_loopback_emulator() {
        // The lane configures the emulator: an absent variable fails here, never skips.
        let emulator = endpoint::gate_from_env().unwrap_or_else(|error| panic!("{error}"));
        assert!(emulator.address().ip().is_loopback());
        let client = BlobClient::new(&emulator);
        let probe = ContainerPair::fresh().unwrap();
        assert!(!client.exists(probe.data(), soon(10)).unwrap(), "a fresh random name does not exist");
    }
}

// 2. Fixture containers.

s7_test! {
    fn containers_are_a_fresh_dns_valid_pair_with_a_short_random_id() {
        for valid in ["dd009-1a2b-0f0f0f0f-data", "abc", "a1-b2-c3"] {
            assert!(blob::dns_valid(valid), "{valid}");
        }
        let long = "a".repeat(64);
        for invalid in ["Dd009-x", "dd009--x", "-abc", "abc-", "ab", "a_b", "dd009.x", "", long.as_str()] {
            assert!(!blob::dns_valid(invalid), "{invalid}");
        }
        let first = Fixture::with_options("containers-first", no_artifacts()).unwrap();
        let second = Fixture::with_options("containers-second", no_artifacts()).unwrap();
        let client = first.blob().clone();
        let pairs = [first.containers().clone(), second.containers().clone()];
        assert_ne!(pairs[0].id(), pairs[1].id());
        for pair in &pairs {
            let (pid, random) = pair.id().split_once('-').unwrap();
            assert_eq!(pid, format!("{:x}", std::process::id()));
            assert_eq!(random.len(), 8, "{}", pair.id());
            assert!(random.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
            assert_eq!(pair.data(), format!("dd009-{}-data", pair.id()));
            assert_eq!(pair.coord(), format!("dd009-{}-coord", pair.id()));
            for name in pair.names() {
                assert!(blob::dns_valid(name), "{name}");
                assert!(client.exists(name, soon(10)).unwrap(), "{name} was created (201)");
            }
        }
        first.finish().unwrap();
        second.finish().unwrap();
        for pair in &pairs {
            for name in pair.names() {
                assert!(!client.exists(name, soon(10)).unwrap(), "{name} was cleaned up");
            }
        }
    }
}

s7_test! {
    fn container_roster_is_persisted_before_the_second_create() {
        let seen: Arc<Mutex<Vec<(usize, String, Value)>>> = Arc::default();
        let observed = seen.clone();
        let options = FixtureOptions {
            before_create: Some(Box::new(move |index, name, roster| {
                let text = std::fs::read(roster).expect("the roster is on disk before each create");
                let roster = serde_json::from_slice(&text).expect("the roster is complete JSON");
                observed.lock().unwrap().push((index, name.to_owned(), roster));
                Ok(())
            })),
            ..no_artifacts()
        };
        let fixture = Fixture::with_options("roster", options).unwrap();
        let pair = fixture.containers().clone();
        let seen = seen.lock().unwrap().clone();
        let states = |roster: &Value| -> Vec<(String, String)> {
            roster["containers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|entry| (entry["name"].as_str().unwrap().into(), entry["state"].as_str().unwrap().into()))
                .collect()
        };
        let state = |name: &str, state: &str| (name.to_owned(), state.to_owned());
        assert_eq!(seen.len(), 2);
        assert_eq!((seen[0].0, seen[0].1.as_str()), (0, pair.data()));
        assert_eq!(states(&seen[0].2), [state(pair.data(), "intended"), state(pair.coord(), "intended")]);
        assert_eq!((seen[1].0, seen[1].1.as_str()), (1, pair.coord()));
        assert_eq!(
            states(&seen[1].2),
            [state(pair.data(), "created"), state(pair.coord(), "intended")],
            "the first container is durably owned before the second create"
        );
        assert_eq!(seen[1].2["endpoint"], fixture.emulator().endpoint());
        fixture.finish().unwrap();
    }
}

s7_test! {
    fn forced_second_create_failure_cleans_up_the_first() {
        let emulator = endpoint::gate_from_env().unwrap();
        let client = BlobClient::new(&emulator);
        let pair = ContainerPair::fresh().unwrap();
        // An unrelated owner already holds the second name: the fixture's second create gets 409.
        assert_eq!(client.create(pair.coord(), soon(10)).unwrap(), 201);
        let options = FixtureOptions {
            pair: Some(pair.clone()),
            ..no_artifacts()
        };
        let error = Fixture::with_options("forced-second-create", options)
            .expect_err("a failed second create must refuse the fixture");
        assert_eq!(error.kind(), Kind::Containers, "{error}");
        assert!(error.message().contains("409") && error.message().contains(pair.coord()), "{error}");
        assert!(!client.exists(pair.data(), soon(10)).unwrap(), "the first container is cleaned up");
        assert!(
            client.exists(pair.coord(), soon(10)).unwrap(),
            "a container the fixture did not create is never deleted"
        );
        // A setup failure is a failure: its evidence is retained, without the key file.
        let root = fixture::root_for("forced-second-create", pair.id());
        let cleanup = read_json(&root.join("cleanup.json"));
        let states: Vec<&str> = cleanup["containers"].as_array().unwrap().iter().map(|entry| entry["state"].as_str().unwrap()).collect();
        assert_eq!(states, ["deleted", "foreign"]);
        assert!(!root.join("secrets/emulator.key").exists());
        assert_eq!(client.delete(pair.coord(), soon(10)).unwrap(), 202);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

s7_test! {
    fn container_create_expects_201_and_cleanup_expects_202_or_404() {
        assert!(blob::cleanup_status_ok(202) && blob::cleanup_status_ok(404));
        for status in [200, 201, 204, 403, 409, 412, 500] {
            assert!(!blob::cleanup_status_ok(status), "{status}");
        }
        let emulator = endpoint::gate_from_env().unwrap();
        let client = BlobClient::new(&emulator);
        let dir = scratch("statuses");
        let pair = ContainerPair::fresh().unwrap();
        let mut roster = Roster::new(dir.join("containers.roster"), emulator.endpoint(), &pair);
        roster.create_all(&client, &mut |_, _, _| Ok(()), soon(20)).unwrap();
        let states = |roster: &Roster| roster.entries().iter().map(|e| e.state.as_str()).collect::<Vec<_>>();
        assert_eq!(states(&roster), ["created", "created"]);
        assert_eq!(client.create(pair.data(), soon(10)).unwrap(), 409, "an existing container answers 409, not 201");
        // A wrongly signed delete answers 403: cleanup fails and both stay owned.
        let forged = BlobClient::with_signing_key(&emulator, &[7; 64]);
        let error = roster.cleanup(&forged, soon(20)).expect_err("403 is not a cleanup");
        assert!(error.message().contains("403"), "{error}");
        for name in pair.names() {
            assert!(client.exists(name, soon(10)).unwrap(), "{name}");
        }
        // Another party already deleted the coordination container: 404 is accepted.
        assert_eq!(client.delete(pair.coord(), soon(10)).unwrap(), 202);
        roster.cleanup(&client, soon(20)).unwrap();
        assert_eq!(states(&roster), ["deleted", "missing"]);
        for name in pair.names() {
            assert!(!client.exists(name, soon(10)).unwrap(), "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

s7_test! {
    fn cleanup_never_lists_or_deletes_unrelated_containers() {
        let fixture = Fixture::with_options("unrelated", no_artifacts()).unwrap();
        // A clone shares the fixture client's request journal.
        let client = fixture.blob().clone();
        let pair = fixture.containers().clone();
        let decoys = [
            format!("dd009-{}-decoy", pair.id()),
            format!("{}x", pair.data()),
            format!("{}x", pair.coord()),
        ];
        for decoy in &decoys {
            assert_eq!(client.create(decoy, soon(10)).unwrap(), 201);
        }
        fixture.finish().unwrap();
        for decoy in &decoys {
            assert!(client.exists(decoy, soon(10)).unwrap(), "{decoy} must survive");
        }
        for name in pair.names() {
            assert!(!client.exists(name, soon(10)).unwrap(), "{name}");
        }
        let journal = client.journal();
        assert!(journal.iter().all(|line| !line.contains("comp=list")), "{journal:?}");
        let deletes: Vec<&String> = journal.iter().filter(|line| line.starts_with("DELETE ")).collect();
        let owned: Vec<String> = pair
            .names()
            .iter()
            .map(|name| format!("DELETE /devstoreaccount1/{name}?restype=container"))
            .collect();
        assert_eq!(deletes, owned.iter().collect::<Vec<_>>(), "exactly the owned pair was deleted");
        for decoy in &decoys {
            assert_eq!(client.delete(decoy, soon(10)).unwrap(), 202);
        }
    }
}

s7_test! {
    fn uncertain_container_creates_are_retained_and_never_deleted() {
        // A failed call says whether its request may have reached the emulator: never when no
        // connection opened, possibly once one did.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let unreachable = gate_with(Some(&format!("http://127.0.0.1:{port}/devstoreaccount1")), None).0.unwrap();
        let failure = BlobClient::new(&unreachable).create("dd009-s7-probe-data", soon(5)).unwrap_err();
        assert!(!failure.sent, "{failure}");
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = silent.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            // Reads the whole request, then closes without an answer.
            let (mut stream, _) = silent.accept().unwrap();
            let mut received = Vec::new();
            let mut chunk = [0; 4096];
            while !received.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk).unwrap() {
                    0 => break,
                    count => received.extend_from_slice(&chunk[..count]),
                }
            }
            received
        });
        let answerless = gate_with(Some(&format!("http://{address}/devstoreaccount1")), None).0.unwrap();
        let failure = BlobClient::new(&answerless).create("dd009-s7-probe-data", soon(5)).unwrap_err();
        assert!(failure.sent, "{failure}");
        let received = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(received.starts_with("PUT /devstoreaccount1/dd009-s7-probe-data?restype=container "), "{received}");
        let client = BlobClient::new(&endpoint::gate_from_env().unwrap());
        // A lost 409: another owner holds the second name, the fixture's real PUT reaches the
        // emulator, and its answer is lost. Nothing proves ownership, so nothing deletes it.
        let pair = ContainerPair::fresh().unwrap();
        assert_eq!(client.create(pair.coord(), soon(10)).unwrap(), 201, "another owner's container");
        let seen = Arc::default();
        let options = FixtureOptions {
            pair: Some(pair.clone()),
            container_api: faulty(Faults { lose_create_answer: Some(pair.coord().into()), ..Faults::default() }, &seen),
            ..no_artifacts()
        };
        let error = Fixture::with_options("lost-create-answer", options).expect_err("an uncertain create refuses the fixture");
        assert_eq!(error.kind(), Kind::Containers, "{error}");
        assert!(error.message().contains("possible leak") && error.message().contains(pair.coord()), "{error}");
        assert_eq!(
            sent_requests(&seen),
            [request("PUT", pair.data()), request("PUT", pair.coord()), request("DELETE", pair.data())],
            "no DELETE of the container whose create is uncertain"
        );
        assert!(client.exists(pair.coord(), soon(10)).unwrap(), "the other owner's container survives");
        assert!(!client.exists(pair.data(), soon(10)).unwrap(), "the proven container is cleaned up");
        let root = fixture::root_for("lost-create-answer", pair.id());
        assert_eq!(read_json(&root.join("manifest.json"))["possible_leaks"], json!([pair.coord()]));
        assert_eq!(container_states(&root.join("cleanup.json")), ["deleted", "unknown"]);
        assert_eq!(read_json(&root.join("cleanup.json"))["possible_leaks"], json!([pair.coord()]));
        assert_eq!(client.delete(pair.coord(), soon(10)).unwrap(), 202);
        std::fs::remove_dir_all(&root).unwrap();
        // Nothing sent: the create cannot have had an effect, so it is not a possible leak, and
        // still never deleted.
        let pair = ContainerPair::fresh().unwrap();
        let seen = Arc::default();
        let options = FixtureOptions {
            pair: Some(pair.clone()),
            container_api: faulty(Faults { refuse_create: Some(pair.coord().into()), ..Faults::default() }, &seen),
            ..no_artifacts()
        };
        let error = Fixture::with_options("unsent-create", options).expect_err("a failed create refuses the fixture");
        assert!(error.message().contains("before anything was sent"), "{error}");
        assert!(!error.message().contains("possible leak"), "{error}");
        assert_eq!(sent_requests(&seen), [request("PUT", pair.data()), request("DELETE", pair.data())]);
        for name in pair.names() {
            assert!(!client.exists(name, soon(10)).unwrap(), "{name}");
        }
        let root = fixture::root_for("unsent-create", pair.id());
        assert_eq!(read_json(&root.join("manifest.json"))["possible_leaks"], json!([]));
        assert_eq!(container_states(&root.join("cleanup.json")), ["deleted", "not-created"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

s7_test! {
    fn setup_failures_and_panics_retain_evidence_through_the_fixture_guard() {
        let client = BlobClient::new(&endpoint::gate_from_env().unwrap());
        // An observer panics before the second create: unwinding drops the fixture, whose guard
        // cleans the created container, removes the key file and retains the evidence.
        let pair = ContainerPair::fresh().unwrap();
        let options = FixtureOptions {
            pair: Some(pair.clone()),
            before_create: Some(Box::new(|index, _, _| {
                assert_eq!(index, 0, "S7 self-test: an observer panics before the second create");
                Ok(())
            })),
            ..no_artifacts()
        };
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Fixture::with_options("observer-panic", options).map(|_| ())
        }));
        assert!(panicked.is_err(), "the observer's panic propagates");
        for name in pair.names() {
            assert!(!client.exists(name, soon(10)).unwrap(), "{name}");
        }
        let root = fixture::root_for("observer-panic", pair.id());
        let manifest = read_json(&root.join("manifest.json"));
        assert!(manifest["reason"].as_str().unwrap().contains("dropped without finish or fail"), "{manifest}");
        assert_eq!(manifest["removed_secret_files"], json!(["secrets/emulator.key"]));
        assert_eq!(container_states(&root.join("cleanup.json")), ["deleted", "intended"]);
        assert!(!root.join("secrets/emulator.key").exists());
        std::fs::remove_dir_all(&root).unwrap();
        // A create error, then a cleanup error: the key file still goes, the evidence is
        // retained, and the container its delete failed for stays owned and reported.
        let pair = ContainerPair::fresh().unwrap();
        let seen = Arc::default();
        let faults = Faults {
            refuse_create: Some(pair.coord().into()),
            refuse_deletes: true,
            ..Faults::default()
        };
        let options = FixtureOptions {
            pair: Some(pair.clone()),
            container_api: faulty(faults, &seen),
            ..no_artifacts()
        };
        let error = Fixture::with_options("create-and-delete-errors", options).expect_err("the fixture refuses");
        assert!(error.message().contains("container cleanup failed") && error.message().contains(pair.data()), "{error}");
        let root = fixture::root_for("create-and-delete-errors", pair.id());
        assert!(!root.join("secrets/emulator.key").exists(), "the key file goes although cleanup failed");
        let manifest = read_json(&root.join("manifest.json"));
        assert_eq!(manifest["removed_secret_files"], json!(["secrets/emulator.key"]));
        assert_eq!(container_states(&root.join("cleanup.json")), ["cleanup-failed", "not-created"]);
        assert!(client.exists(pair.data(), soon(10)).unwrap(), "the container whose delete failed stays");
        assert_eq!(client.delete(pair.data(), soon(10)).unwrap(), 202);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

// 3. TempDir and evidence.

s7_test! {
    fn success_removes_only_the_owned_tree() {
        let fixture = Fixture::with_options("owned-tree", no_artifacts()).unwrap();
        let root = fixture.root().to_path_buf();
        let name = root.file_name().unwrap().to_str().unwrap().to_owned();
        let sibling = root.with_file_name(format!("{name}-sibling"));
        std::fs::create_dir(&sibling).unwrap();
        std::fs::write(sibling.join("canary"), b"outside the owned tree").unwrap();
        std::fs::create_dir_all(root.join("logs/nested")).unwrap();
        std::fs::write(root.join("logs/nested/file"), b"owned").unwrap();
        std::os::unix::fs::symlink(&sibling, root.join("link-to-sibling")).unwrap();
        std::os::unix::fs::symlink(sibling.join("canary"), root.join("logs/link-to-canary")).unwrap();
        fixture.finish().unwrap();
        assert!(std::fs::symlink_metadata(&root).is_err(), "the owned tree is gone");
        assert_eq!(std::fs::read(sibling.join("canary")).unwrap(), b"outside the owned tree");
        std::fs::remove_dir_all(&sibling).unwrap();
    }
}

s7_test! {
    fn failure_retains_the_tree_outside_the_checkout_with_a_container_manifest() {
        let checkout = fixture::checkout_dir();
        assert_eq!(
            fixture::outside_checkout(&checkout.join("tests"), &checkout).unwrap_err().kind(),
            Kind::Fixture,
            "a temporary parent inside the checkout is refused"
        );
        assert!(fixture::outside_checkout(&std::env::temp_dir(), &checkout).is_ok());
        let artifacts = scratch("retention-artifacts");
        let fixture = Fixture::with_options("retention", artifacts_at(&artifacts)).unwrap();
        let client = fixture.blob().clone();
        let pair = fixture.containers().clone();
        let root = fixture.root().to_path_buf();
        let retained = fixture.fail("S7a self-test: a deliberate failure exercises retention");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        assert_eq!(retained.root, root);
        assert!(root.is_dir(), "a failure retains the tree");
        assert!(!root.canonicalize().unwrap().starts_with(checkout.canonicalize().unwrap()));
        let manifest = read_json(&retained.manifest);
        assert_eq!(manifest["schema"], "vlite.ha-s7-evidence/1");
        assert_eq!(manifest["case"], "retention");
        assert_eq!(manifest["outcome"], "failed");
        assert!(manifest["reason"].as_str().unwrap().contains("deliberate failure"));
        let containers: Vec<(String, String, String)> = manifest["containers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                let field = |key: &str| entry[key].as_str().unwrap().to_owned();
                (field("role"), field("name"), field("state"))
            })
            .collect();
        let owned = |role: &str, name: &str| (role.to_owned(), name.to_owned(), "created".to_owned());
        assert_eq!(containers, [owned("data", pair.data()), owned("coord", pair.coord())]);
        // Containers go only after packaging, and the outcome is recorded.
        let cleanup = read_json(&root.join("cleanup.json"));
        let outcomes: Vec<&str> = cleanup["containers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["state"].as_str().unwrap())
            .collect();
        assert_eq!(outcomes, ["deleted", "deleted"]);
        for name in pair.names() {
            assert!(!client.exists(name, soon(10)).unwrap(), "{name}");
        }
        // The copy for the CI artifact: evidence files, no database.
        let artifact = retained.artifact.clone().expect("an artifact copy");
        assert!(artifact.starts_with(&artifacts));
        for file in ["manifest.json", "secret-scan.json", "cleanup.json", "containers.roster"] {
            assert!(artifact.join(file).is_file(), "{file}");
        }
        // The files written after the first copy reach it in their final form.
        assert_eq!(read_json(&artifact.join("secret-scan.json"))["phase"], "final");
        assert_eq!(container_states(&artifact.join("containers.roster")), ["deleted", "deleted"]);
        assert!(files(&artifact).iter().all(|file| file.extension() != Some(OsStr::new("vlite"))));
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
    }
}

s7_test! {
    fn packaging_removes_capability_and_key_files() {
        let artifacts = scratch("secret-files");
        let mut fixture = Fixture::with_options("secret-files", artifacts_at(&artifacts)).unwrap();
        let capability = fixture.capability("packaged").unwrap();
        let key = fixture.key_file().to_path_buf();
        assert_eq!(std::fs::read_to_string(&key).unwrap(), DEVELOPMENT_KEY);
        assert!(capability.path().is_file());
        let retained = fixture.fail("S7a self-test: secret files are never packaged");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        assert!(!capability.path().exists() && !key.exists());
        assert!(capability.removed());
        let manifest = read_json(&retained.manifest);
        let removed: Vec<&str> = manifest["removed_secret_files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| path.as_str().unwrap())
            .collect();
        let expected = format!("control/{}.capability", capability.run().as_str());
        assert_eq!(removed, [expected.as_str(), "secrets/emulator.key"]);
        let artifact = retained.artifact.clone().expect("an artifact copy");
        for tree in [&retained.root, &artifact] {
            for file in files(tree) {
                let name = file.file_name().unwrap().to_string_lossy();
                assert!(!name.ends_with(".capability") && !name.ends_with(".key"), "{}", file.display());
            }
        }
        std::fs::remove_dir_all(&retained.root).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
    }
}

s7_test! {
    fn secret_scan_demonstrably_runs_and_finds_planted_secrets() {
        // Nothing to look for is not a demonstrated scan.
        assert_eq!(SecretSet::default().self_check().unwrap_err().kind(), Kind::Evidence);
        // A clean failure: the report shows what was scanned.
        let mut clean = Fixture::with_options("scan-clean", no_artifacts()).unwrap();
        clean.capability("clean").unwrap();
        let retained = clean.fail("S7a self-test: a clean secret scan");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        let scan = retained.scan.expect("the scan ran");
        assert!(scan.files >= 2 && scan.bytes > 0, "{scan:?}");
        assert_eq!(scan.needles, 5, "the key as text and bytes; the token as hex, upper hex and bytes");
        let report = read_json(&retained.root.join("secret-scan.json"));
        assert_eq!(report["self_check"], "passed");
        assert_eq!(report["files"], scan.files);
        assert_eq!(report["needles"], 5);
        std::fs::remove_dir_all(&retained.root).unwrap();
        // A planted secret: packaging fails closed, names the file, never prints the secret, uploads nothing.
        for planted in ["token", "upper-token", "raw-token", "key"] {
            let artifacts = scratch("planted");
            let mut fixture = Fixture::with_options("scan-planted", artifacts_at(&artifacts)).unwrap();
            let capability = fixture.capability("planted").unwrap();
            let token = capability.token_hex();
            let raw: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&token[2 * i..2 * i + 2], 16).unwrap()).collect();
            let secret: Vec<u8> = match planted {
                "token" => token.clone().into_bytes(),
                "upper-token" => token.to_uppercase().into_bytes(),
                "raw-token" => raw,
                _ => DEVELOPMENT_KEY.as_bytes().to_vec(),
            };
            let mut leaked = b"leaked ".to_vec();
            leaked.extend_from_slice(&secret);
            std::fs::write(fixture.root().join("logs/planted.log"), leaked).unwrap();
            let retained = fixture.fail("S7a self-test: a planted secret");
            let problems = retained.problems.join("\n");
            assert!(problems.contains("logs/planted.log"), "{planted}: {problems}");
            assert!(!problems.contains(&token) && !problems.contains(DEVELOPMENT_KEY), "{planted}");
            assert!(retained.scan.is_none() && retained.artifact.is_none(), "{planted}");
            assert!(std::fs::read_dir(&artifacts).unwrap().next().is_none(), "{planted}: nothing to upload");
            std::fs::remove_dir_all(&retained.root).unwrap();
            std::fs::remove_dir_all(&artifacts).unwrap();
        }
    }
}

s7_test! {
    fn packaging_fails_closed_when_the_scan_cannot_be_demonstrated() {
        for unscannable in ["fifo", "symlink"] {
            let artifacts = scratch("undemonstrable");
            let fixture = Fixture::with_options("scan-undemonstrable", artifacts_at(&artifacts)).unwrap();
            let entry = fixture.root().join(format!("logs/unscannable.{unscannable}"));
            if unscannable == "fifo" {
                let path = CString::new(entry.as_os_str().as_bytes()).unwrap();
                // SAFETY: a valid NUL-terminated path.
                assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
            } else {
                std::os::unix::fs::symlink("/etc/hostname", &entry).unwrap();
            }
            let retained = fixture.fail("S7a self-test: an entry the scan cannot read");
            let problems = retained.problems.join("\n");
            assert!(problems.contains("cannot be demonstrated"), "{unscannable}: {problems}");
            assert!(problems.contains(&format!("logs/unscannable.{unscannable}")), "{problems}");
            assert!(retained.scan.is_none() && retained.artifact.is_none(), "{unscannable}");
            assert!(std::fs::read_dir(&artifacts).unwrap().next().is_none(), "{unscannable}");
            std::fs::remove_dir_all(&retained.root).unwrap();
            std::fs::remove_dir_all(&artifacts).unwrap();
        }
    }
}

s7_test! {
    fn secret_bearing_names_never_reach_diagnostics_or_stderr() {
        if let Some(spec) = std::env::var_os(CANARY_VAR) {
            return Canary::run(spec.to_str().unwrap());
        }
        let reports = scratch("canary-reports");
        run_case("secret-names", |fixture| {
            for mode in ["file", "dir", "late"] {
                let report = reports.join(format!("{mode}.txt"));
                let args = [CANARY_TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"];
                let mut spec = WriterSpec::self_test_program(std::env::current_exe().unwrap(), args)
                    .with_env(ENDPOINT_VAR, std::env::var_os(ENDPOINT_VAR).unwrap())
                    .with_env(CANARY_VAR, format!("{mode}:{}", report.display()));
                if let Some(key) = std::env::var_os(KEY_VAR) {
                    spec = spec.with_env(KEY_VAR, key);
                }
                let child = fixture.spawn_writer(&format!("canary-{mode}"), spec)?;
                let status = child.wait_exit(fixture.deadline())?;
                assert!(child.handle().drains_done(soon(10)), "{mode}: the canary's output is complete");
                let text = std::fs::read_to_string(&report).unwrap_or_default();
                let _ = std::fs::remove_file(&report);
                let mut lines = text.lines();
                let token = lines.next().unwrap_or_default().to_owned();
                // The canary's token is this case's secret too, so no evidence of it is uploaded.
                for form in [token.clone(), token.to_uppercase()] {
                    fixture.add_secret("canary token", form.into_bytes());
                }
                let (stdout_log, stderr_log) = child.log_paths();
                let output = [std::fs::read(stdout_log).unwrap(), std::fs::read(stderr_log).unwrap()].concat();
                let printed = String::from_utf8_lossy(&output);
                assert!(status.success() && token.len() == 64, "{mode}: the canary failed its own checks ({status:?})");
                assert!(!holds_token(&output, &token), "{mode}: the token reached the canary's stdout or stderr");
                // Every path printed its diagnostics.
                let marker = if mode == "late" { "<redacted control token" } else { "the name is withheld" };
                assert!(printed.contains(marker), "{mode}: {printed}");
                assert!(printed.contains("S7 case canary-fail retained its evidence"), "{mode}: {printed}");
                assert!(printed.contains("S7 fixture canary-drop: S7 case canary-drop retained its evidence"), "{mode}: {printed}");
                if mode != "late" {
                    assert!(printed.contains("S7 case canary-error failed: "), "{mode}: {printed}");
                    assert!(printed.contains("S7 case canary-panic retained its evidence"), "{mode}: {printed}");
                }
                for root in lines {
                    std::fs::remove_dir_all(root).unwrap();
                }
            }
            Ok(())
        });
        std::fs::remove_dir(&reports).unwrap();
    }
}

s7_test! {
    fn final_secret_scan_covers_every_retained_file_with_or_without_an_artifact() {
        // Without an artifact copy too, the final scan covers the files written after the
        // first (cleanup, the final roster), and its report lists every retained file.
        let mut fixture = Fixture::with_options("final-scan", no_artifacts()).unwrap();
        fixture.capability("final").unwrap();
        let retained = fixture.fail("S7 self-test: the final scan");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        let scan = retained.scan.clone().expect("every scan passed");
        let report = read_json(&retained.root.join("secret-scan.json"));
        assert_eq!((&report["phase"], &report["self_check"]), (&json!("final"), &json!("passed")));
        let listed: Vec<String> = report["paths"].as_array().unwrap().iter().map(|path| path.as_str().unwrap().to_owned()).collect();
        let retained_files: Vec<String> = files(&retained.root)
            .iter()
            .map(|file| file.strip_prefix(&retained.root).unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(listed, retained_files, "every final regular file is in the final scan");
        for late in ["cleanup.json", "containers.roster", "manifest.json", "secret-scan.json"] {
            assert!(listed.iter().any(|path| path == late), "{late}: {listed:?}");
        }
        assert_eq!(scan.paths, listed);
        std::fs::remove_dir_all(&retained.root).unwrap();
        // A secret that first appears after the first scan, here while the containers are
        // cleaned, fails the final scan: no proof, and the artifact copy is withdrawn.
        for with_artifact in [false, true] {
            let artifacts = scratch("late-secret");
            let pair = ContainerPair::fresh().unwrap();
            let late = fixture::root_for("late-secret", pair.id()).join("logs/late.log");
            let options = FixtureOptions {
                pair: Some(pair),
                artifact_dir: if with_artifact { ArtifactDir::At(artifacts.clone()) } else { ArtifactDir::Disabled },
                container_api: Some(Box::new(move |client: BlobClient| -> Box<dyn ContainerApi + Send> {
                    Box::new(PlantOnDelete { inner: client, path: late })
                })),
                ..FixtureOptions::default()
            };
            let fixture = Fixture::with_options("late-secret", options).unwrap();
            let retained = fixture.fail("S7 self-test: a secret written after the first scan");
            let problems = retained.problems.join("\n");
            assert!(problems.contains("in logs/late.log"), "{with_artifact}: {problems}");
            assert!(!problems.contains(DEVELOPMENT_KEY), "{with_artifact}");
            assert!(retained.scan.is_none() && retained.artifact.is_none(), "{with_artifact}: {retained:?}");
            assert!(std::fs::read_dir(&artifacts).unwrap().next().is_none(), "{with_artifact}: nothing to upload");
            std::fs::remove_dir_all(&retained.root).unwrap();
            std::fs::remove_dir_all(&artifacts).unwrap();
        }
    }
}

// 4. Capability file.

s7_test! {
    fn capability_file_is_create_new_0600_with_a_fresh_token_and_valid_run_id() {
        let longest = "A".repeat(64);
        for valid in ["a", "s7-run-1", "-", longest.as_str()] {
            assert!(RunId::new(valid).is_ok(), "{valid}");
        }
        let too_long = "a".repeat(65);
        for invalid in ["", too_long.as_str(), "a_b", "a b", "\u{e9}", "a/b", "a.b"] {
            assert_eq!(RunId::new(invalid).unwrap_err().kind(), Kind::Capability, "{invalid:?}");
        }
        run_case("capability-file", |fixture| {
            let alpha = fixture.capability("alpha")?;
            let beta = fixture.capability("beta")?;
            for capability in [&alpha, &beta] {
                let meta = std::fs::symlink_metadata(capability.path()).unwrap();
                assert!(meta.file_type().is_file());
                assert_eq!(meta.permissions().mode() & 0o7777, 0o600);
                assert_eq!(meta.nlink(), 1);
                // SAFETY: geteuid has no preconditions.
                assert_eq!(meta.uid(), unsafe { libc::geteuid() });
                assert!(capability.path().starts_with(fixture.root().join("control")));
                let body = read_json(capability.path());
                let object = body.as_object().unwrap();
                assert_eq!(object.keys().collect::<Vec<_>>(), ["run", "token"]);
                assert_eq!(object["run"], capability.run().as_str());
                let token = object["token"].as_str().unwrap();
                assert_eq!(token, capability.token_hex());
                assert_eq!(token.len(), 64);
                assert!(token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
                assert!(token.bytes().any(|b| b != b'0'));
                let run = capability.run().as_str();
                assert!((1..=64).contains(&run.len()));
                assert!(run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
            }
            assert_ne!(alpha.token_hex(), beta.token_hex(), "every capability gets a fresh random token");
            assert_ne!(alpha.run(), beta.run());
            // create_new: an existing capability is never overwritten or removed.
            let before = std::fs::read(alpha.path()).unwrap();
            let again = Capability::create(alpha.path().parent().unwrap(), alpha.run().clone());
            assert_eq!(again.unwrap_err().kind(), Kind::Capability);
            assert_eq!(std::fs::read(alpha.path()).unwrap(), before);
            Ok(())
        });
    }
}

s7_test! {
    fn capability_token_never_reaches_argv_logs_or_artifacts() {
        let artifacts = scratch("capability-leak");
        let mut fixture = Fixture::with_options("capability-leak", artifacts_at(&artifacts)).unwrap();
        let capability = fixture.capability("argv").unwrap();
        let token = capability.token_hex();
        let raw: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&token[2 * i..2 * i + 2], 16).unwrap()).collect();
        let forms = [token.clone().into_bytes(), token.to_uppercase().into_bytes(), raw];
        let leaks = |bytes: &[u8]| {
            forms.iter().any(|form| bytes.windows(form.len()).any(|window| window == form.as_slice()))
        };
        // argv and environment: a controlled spawn carries only the capability path.
        let command = legacy(&fixture, "argv").control(&capability).command(fixture.root());
        for arg in command.get_args() {
            assert!(!leaks(arg.as_bytes()));
        }
        let control: Vec<_> = command.get_envs().filter(|(name, _)| *name == "VLITE_HA_CONTROL").collect();
        assert_eq!(control, [(OsStr::new("VLITE_HA_CONTROL"), Some(capability.path().as_os_str()))]);
        for (name, value) in command.get_envs() {
            assert!(!leaks(name.as_bytes()) && !value.is_some_and(|value| leaks(value.as_bytes())));
        }
        // Diagnostics never print it, and drained output would be redacted.
        assert!(!leaks(format!("{capability:?}").as_bytes()));
        assert!(!leaks(format!("{fixture:?}").as_bytes()));
        let mut secrets = SecretSet::default();
        secrets.add("control token", token.as_bytes().to_vec());
        let (redacted, hits) = secrets.redact(&format!("a {token} b {token}"));
        assert_eq!(hits, 2);
        assert!(!leaks(redacted.as_bytes()) && redacted.contains("<redacted"), "{redacted}");
        // A real child's drained logs and the packaged evidence never hold it.
        let mut writer = fixture.spawn_writer("argv-legacy", legacy(&fixture, "argv-legacy")).unwrap();
        let port = writer.wait_listening(soon(30)).unwrap();
        assert_eq!(port.call(&RequestSpec::get("/health"), soon(10)).unwrap().status, 200);
        writer.terminate(Duration::from_secs(20), Duration::from_secs(10)).unwrap();
        assert_eq!(writer.secret_hits(), 0);
        let retained = fixture.fail("S7a self-test: the token is absent from evidence");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        assert_eq!(retained.scan.expect("the scan ran").needles, 5);
        let artifact = retained.artifact.clone().expect("an artifact copy");
        assert!(files(&artifact).iter().any(|file| file.ends_with("logs/argv-legacy.stderr.log")));
        for tree in [&retained.root, &artifact] {
            for file in files(tree) {
                assert!(!leaks(&std::fs::read(&file).unwrap()), "{}", file.display());
            }
        }
        std::fs::remove_dir_all(&retained.root).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
    }
}

s7_test! {
    fn capability_file_is_removed_at_finish() {
        let mut fixture = Fixture::with_options("capability-finish", no_artifacts()).unwrap();
        let capability = fixture.capability("finish").unwrap();
        let path = capability.path().to_path_buf();
        assert!(path.is_file() && !capability.removed());
        fixture.finish().unwrap();
        assert!(capability.removed(), "finish removes each capability itself");
        assert!(!path.exists());
        // A capability dropped outside a fixture removes its file too.
        let dir = scratch("capability-drop");
        let standalone = Capability::create(&dir, RunId::fresh("drop").unwrap()).unwrap();
        let standalone_path = standalone.path().to_path_buf();
        assert!(standalone_path.is_file());
        drop(standalone);
        assert!(!standalone_path.exists());
        std::fs::remove_dir(&dir).expect("nothing is left behind");
    }
}

// 5. Process guard.

s7_test! {
    fn guard_is_installed_immediately_after_spawn() {
        run_case("guard-immediate", |fixture| {
            let spec = legacy(fixture, "injected").inject_post_spawn_failure();
            let error = fixture.spawn_writer("injected", spec).expect_err("the injected failure surfaces");
            assert_eq!(error.kind(), Kind::Injected, "{error}");
            let pid = error.pid().expect("the injected failure names the spawned child");
            assert_reaped(pid, "the guard installed at spawn killed and reaped the child before the error returned");
            Ok(())
        });
    }
}

s7_test! {
    fn stdout_and_stderr_drain_on_separate_threads() {
        run_case("drains", |fixture| {
            let mut writer = fixture.spawn_writer("drained", legacy(fixture, "drained"))?;
            let port = writer.wait_listening(soon(30))?;
            // Every request logs one stderr line: together several times a 64 KiB
            // pipe, so an undrained stderr would stall the writer and these calls.
            let mut last = String::new();
            for _ in 0..2000 {
                let observed = port.call(&RequestSpec::get("/health"), soon(10))?;
                assert_eq!(observed.status, 200);
                last = observed.request_id;
            }
            let needle = format!("\"request_id\":\"{last}\"");
            let frame = writer
                .wait_frame(soon(10), |frame| frame.stream == Stream::Stderr && frame.text.contains(&needle))
                .expect("the last request's stderr line was drained");
            assert!(!frame.truncated);
            let ring = writer.ring();
            assert!(ring.dropped > 0, "the bounded ring overflowed and says so: {}", ring.report());
            assert!(ring.report().contains("dropped"), "{}", ring.report());
            let (stdout_log, stderr_log) = writer.log_paths();
            let stdout = std::fs::read_to_string(stdout_log).unwrap();
            assert_eq!(stdout.lines().filter(|line| line.starts_with("LISTENING ")).count(), 1, "{stdout}");
            let stderr_bytes = std::fs::metadata(stderr_log).unwrap().len();
            assert!(stderr_bytes > 128 * 1024, "{stderr_bytes} stderr bytes");
            Ok(())
        });
    }
}

s7_test! {
    fn frame_reader_is_bounded_and_ring_reports_truncation() {
        let mut input = b"short\n".to_vec();
        input.extend_from_slice(&[b'x'; 200]);
        input.extend_from_slice(b"\ncrlf\r\nbad \xff utf8 \x07 bell\ntail without newline");
        let mut reader = FrameReader::new(Stream::Stderr, &input[..], 64);
        let frames: Vec<Frame> = std::iter::from_fn(|| reader.next_frame().unwrap()).collect();
        assert_eq!(frames.len(), 5);
        assert_eq!((frames[0].text.as_str(), frames[0].truncated, frames[0].terminated), ("short", false, true));
        assert_eq!(frames[1].text, "x".repeat(64));
        assert!(frames[1].truncated && frames[1].terminated);
        assert_eq!(frames[2].text, "crlf");
        assert!(frames[3].text.contains('\u{fffd}') && !frames[3].text.contains('\u{7}'), "{:?}", frames[3]);
        assert_eq!((frames[4].text.as_str(), frames[4].terminated), ("tail without newline", false));
        assert_eq!(frames.iter().map(|frame| frame.seq).collect::<Vec<_>>(), [1, 2, 3, 4, 5]);
        assert!(frames.iter().all(|frame| frame.stream == Stream::Stderr));
        // An endless line never grows past the bound.
        let endless = std::io::repeat(b'y').take(8 * 1024 * 1024);
        let mut reader = FrameReader::new(Stream::Stdout, endless, 1024);
        let frame = reader.next_frame().unwrap().unwrap();
        assert_eq!(frame.text.len(), 1024);
        assert!(frame.truncated && !frame.terminated);
        assert!(reader.next_frame().unwrap().is_none());
        // The ring keeps the newest frames and reports what it dropped and truncated.
        let mut ring = Ring::new(3, 1 << 20);
        for frame in frames.iter().cloned() {
            ring.push(frame);
        }
        let snapshot = ring.snapshot();
        assert_eq!(snapshot.frames.iter().map(|frame| frame.seq).collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!((snapshot.dropped, snapshot.truncated, snapshot.total), (2, 1, 5));
        let report = snapshot.report();
        assert!(report.contains("2 dropped") && report.contains("1 truncated"), "{report}");
        // A byte bound evicts too.
        let mut small = Ring::new(100, 70);
        for frame in frames.iter().cloned() {
            small.push(frame);
        }
        let snapshot = small.snapshot();
        assert!(snapshot.dropped > 0);
        assert!(snapshot.frames.iter().map(|frame| frame.text.len()).sum::<usize>() <= 70);
    }
}

s7_test! {
    fn spawns_the_real_server_as_a_plain_local_legacy_writer() {
        run_case("legacy-writer", |fixture| {
            let database = fixture.root().join("legacy.vlite");
            let spec = WriterSpec::legacy_local(&database);
            let args: Vec<String> = spec.args().iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
            assert_eq!(args[0], database.to_string_lossy());
            for pair in [["--serve-mode", "writer"], ["--bind", "127.0.0.1:0"], ["--durability", "full"]] {
                assert!(args.windows(2).any(|window| window == pair), "{args:?}");
            }
            assert!(args.iter().any(|arg| arg == "--insecure-local"), "{args:?}");
            for absent in [
                "--authority-target-file",
                "--authority-shared-key-file",
                "--archive-policy-file",
                "--writer-profile",
                "--writer-image-root",
                "--grpc-bind",
            ] {
                assert!(!args.iter().any(|arg| arg == absent), "no authority: {absent}");
            }
            let mut writer = fixture.spawn_writer("legacy", spec)?;
            assert_eq!(writer.program(), Path::new(env!("CARGO_BIN_EXE_vlite-server")));
            let port = writer.wait_listening(soon(30))?;
            assert!(port.address().ip().is_loopback() && port.address().port() != 0);
            let health = port.call(&RequestSpec::get("/health"), soon(10))?;
            assert_eq!(health.status, 200);
            assert_eq!(health.header("x-vlite-epoch"), None, "a writer without authority has no epoch");
            let put = port.call(&RequestSpec::put_json("/v1/vectors/7", &json!({"vector": [1.0, 2.0]})), soon(10))?;
            assert!(matches!(put.status, 200 | 204), "{put:?}");
            let get = port.call(&RequestSpec::get("/v1/vectors/7"), soon(10))?;
            assert_eq!(get.status, 200, "{get:?}");
            assert_eq!(get.json()?["vector"], json!([1.0, 2.0]));
            assert_eq!(port.call(&RequestSpec::get("/ready"), soon(10))?.status, 200);
            assert!(database.is_file());
            let termination = writer.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert!(matches!(termination, Termination::AfterTerm(_)), "{termination:?}");
            Ok(())
        });
    }
}

s7_test! {
    fn listening_frames_parse_and_validate_a_loopback_port() {
        assert_eq!(frames::parse_listening("LISTENING http://127.0.0.1:43210").unwrap(), Some(address("127.0.0.1:43210")));
        assert_eq!(frames::parse_listening("LISTENING http://[::1]:43210").unwrap(), Some(address("[::1]:43210")));
        for other in ["", "server starting", "listening http://127.0.0.1:1", " LISTENING http://127.0.0.1:1"] {
            assert_eq!(frames::parse_listening(other).unwrap(), None, "{other:?}");
        }
        for refused in [
            "LISTENING",
            "LISTENING ",
            "LISTENING http://0.0.0.0:43210",
            "LISTENING http://10.0.0.1:80",
            "LISTENING http://127.0.0.1:0",
            "LISTENING https://127.0.0.1:443",
            "LISTENING grpc://127.0.0.1:5000",
            "LISTENING http://localhost:80",
            "LISTENING http://127.0.0.1:43210 ",
            "LISTENING  http://127.0.0.1:43210",
            "LISTENING http://127.0.0.1",
            "LISTENING http://127.0.0.1:43210/",
            "LISTENINGS http://127.0.0.1:43210",
        ] {
            assert_eq!(frames::parse_listening(refused).unwrap_err().kind(), Kind::Protocol, "{refused:?}");
        }
        // One data listener per child; a truncated, unterminated or stderr frame is never trusted.
        let mut protocol = StdoutProtocol::default();
        assert_eq!(
            protocol.observe(&stdout("LISTENING http://127.0.0.1:43210")).unwrap(),
            StdoutEvent::Listening(address("127.0.0.1:43210"))
        );
        assert_eq!(protocol.data_address(), Some(address("127.0.0.1:43210")));
        assert_eq!(protocol.observe(&stdout("LISTENING http://127.0.0.1:43211")).unwrap_err().kind(), Kind::Protocol);
        let mut truncated = stdout("LISTENING http://127.0.0.1:43210");
        truncated.truncated = true;
        assert_eq!(StdoutProtocol::default().observe(&truncated).unwrap_err().kind(), Kind::Protocol);
        let mut unterminated = stdout("LISTENING http://127.0.0.1:43210");
        unterminated.terminated = false;
        assert_eq!(StdoutProtocol::default().observe(&unterminated).unwrap_err().kind(), Kind::Protocol);
        let mut stderr = stdout("LISTENING http://127.0.0.1:43210");
        stderr.stream = Stream::Stderr;
        assert_eq!(StdoutProtocol::default().observe(&stderr).unwrap_err().kind(), Kind::Protocol);
    }
}

s7_test! {
    fn data_port_calls_are_serialized_and_request_ids_tracked() {
        let mut counter = RequestCounter::new(4242);
        assert_eq!(counter.next_id(), "4242-1");
        assert_eq!(counter.accept(Some("4242-1")).unwrap(), 1);
        assert_eq!(counter.accept(Some("4242-2")).unwrap(), 2);
        assert_eq!(counter.next_id(), "4242-3");
        for refused in [
            None,
            Some(""),
            Some("4242-2"),
            Some("4242-4"),
            Some("4243-3"),
            Some("4242-03"),
            Some("4242-"),
            Some("-3"),
            Some("4242-3-1"),
            Some("4242-+3"),
            Some("x-3"),
            Some("4242-0"),
        ] {
            let mut probe = RequestCounter::new(4242);
            probe.accept(Some("4242-1")).unwrap();
            probe.accept(Some("4242-2")).unwrap();
            assert_eq!(probe.accept(refused).unwrap_err().kind(), Kind::DataPort, "{refused:?}");
        }
        run_case("data-port", |fixture| {
            let mut writer = fixture.spawn_writer("serialized", legacy(fixture, "serialized"))?;
            let port = writer.wait_listening(soon(30))?;
            let pid = writer.pid();
            for expected in 1..=5u64 {
                assert_eq!(port.next_request_id()?, format!("{pid}-{expected}"));
                let observed = port.call(&RequestSpec::get("/health"), soon(10))?;
                assert_eq!((observed.counter, observed.request_id.as_str()), (expected, format!("{pid}-{expected}").as_str()));
            }
            // A pending call holds the port: another call is refused, never queued or interleaved.
            let pending = port.begin_call(&RequestSpec::get("/health"), soon(10))?;
            for refused in [
                port.call(&RequestSpec::get("/health"), soon(10)).unwrap_err(),
                port.begin_call(&RequestSpec::get("/health"), soon(10)).err().unwrap(),
            ] {
                assert_eq!(refused.kind(), Kind::DataPort);
                assert!(refused.message().contains("busy"), "{refused}");
            }
            assert_eq!(pending.finish(soon(10))?.counter, 6);
            // A request that bypasses the harness is detected by the next call.
            let mut rogue = TcpStream::connect(port.address()).unwrap();
            rogue.write_all(b"GET /health HTTP/1.1\r\nHost: s7\r\nConnection: close\r\n\r\n").unwrap();
            let mut reply = Vec::new();
            rogue.read_to_end(&mut reply).unwrap();
            assert!(String::from_utf8_lossy(&reply).contains(&format!("x-request-id: {pid}-7")));
            let detected = port.call(&RequestSpec::get("/health"), soon(10)).unwrap_err();
            assert_eq!(detected.kind(), Kind::DataPort);
            assert!(
                detected.message().contains(&format!("{pid}-8")) && detected.message().contains(&format!("{pid}-7")),
                "{detected}"
            );
            // The counter is never silently resynchronized.
            assert_eq!(port.call(&RequestSpec::get("/health"), soon(10)).unwrap_err().kind(), Kind::DataPort);
            assert!(port.next_request_id().is_err());
            Ok(())
        });
    }
}

s7_test! {
    fn reap_is_bounded_term_then_kill() {
        run_case("reap", |fixture| {
            let mut graceful = fixture.spawn_writer("graceful", legacy(fixture, "graceful"))?;
            graceful.wait_listening(soon(30))?;
            let pid = graceful.pid();
            match graceful.terminate(Duration::from_secs(20), Duration::from_secs(10))? {
                Termination::AfterTerm(status) => {
                    assert!(status.success() || status.signal() == Some(libc::SIGTERM), "{status:?}");
                }
                other => panic!("a live writer stops on TERM: {other:?}"),
            }
            assert_reaped(pid, "a graceful stop reaps");
            // A stopped child cannot act on TERM: the bounded grace ends in KILL. The stop is
            // observed, never assumed from SIGSTOP's delivery, and the observation never reaps.
            let mut stopped = fixture.spawn_writer("stopped", legacy(fixture, "stopped"))?;
            stopped.wait_listening(soon(30))?;
            let pid = stopped.pid();
            let unstopped = stopped.wait_stopped(Instant::now() + Duration::from_millis(200))?;
            assert!(!unstopped, "a running child is never reported stopped");
            assert!(stopped.signal(libc::SIGSTOP)?);
            assert!(stopped.wait_stopped(soon(10))?, "the child is observed stopped");
            assert_eq!(process::observe_child(pid)?, Observed::Stopped, "observing did not consume the stop");
            let (term_grace, kill_grace) = (Duration::from_millis(1500), Duration::from_secs(10));
            let started = Instant::now();
            match stopped.terminate(term_grace, kill_grace)? {
                Termination::AfterKill(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
                other => panic!("a stopped child is killed after the TERM grace: {other:?}"),
            }
            let elapsed = started.elapsed();
            assert!(elapsed >= term_grace, "the TERM grace was waited out: {elapsed:?}");
            // At most both graces, the drains' bound and scheduling slack.
            let bound = term_grace + kill_grace + process::DRAIN_GRACE + Duration::from_secs(5);
            assert!(elapsed < bound, "{elapsed:?} exceeds {bound:?}");
            assert_reaped(pid, "a killed child is reaped");
            // Once reaped, the PID is never signalled again.
            assert!(matches!(
                stopped.terminate(Duration::from_secs(1), Duration::from_secs(1))?,
                Termination::AlreadyExited(_)
            ));
            assert!(!stopped.signal(libc::SIGTERM)?);
            Ok(())
        });
    }
}

s7_test! {
    fn drop_during_panic_neither_panics_nor_blocks() {
        run_case("drop-during-panic", |fixture| {
            let mut writer = fixture.spawn_writer("panicking", legacy(fixture, "panicking"))?;
            writer.wait_listening(soon(30))?;
            let pid = writer.pid();
            // Stopped, the child cannot act on TERM: a drop that waited out a TERM grace would block.
            assert!(writer.signal(libc::SIGSTOP)?);
            assert!(writer.wait_stopped(soon(10))?, "the child is observed stopped");
            // The drop's own bounds and scheduling slack.
            let bound = process::DROP_REAP + process::DROP_DRAIN + Duration::from_secs(5);
            let (sender, receiver) = mpsc::channel();
            let started = Instant::now();
            let thread = std::thread::spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    let _owned = writer;
                    panic!("S7a deliberate panic while a process guard is live");
                }));
                let message = outcome
                    .err()
                    .and_then(|payload| payload.downcast_ref::<&str>().map(|text| (*text).to_owned()));
                let _ = sender.send(message);
            });
            let message = receiver
                .recv_timeout(bound)
                .expect("dropping a guard during a panic must not block");
            assert_eq!(message.as_deref(), Some("S7a deliberate panic while a process guard is live"));
            assert!(started.elapsed() < bound);
            thread.join().expect("the guard's drop did not panic while unwinding");
            assert_reaped(pid, "the guard's drop reaped the stopped child");
            Ok(())
        });
    }
}

s7_test! {
    fn outer_watchdog_terminates_and_reaps() {
        run_case("watchdog", |fixture| {
            let mut writer = fixture.spawn_writer("wedged", legacy(fixture, "wedged"))?;
            writer.wait_listening(soon(30))?;
            let pid = writer.pid();
            assert!(fixture.watchdog().watched_pids().contains(&pid), "the fixture watchdog owns every child");
            assert_eq!(fixture.watchdog().deadline(), fixture.deadline());
            // A stopped child and a wait only its death can end: the watchdog must escalate to KILL and reap.
            assert!(writer.signal(libc::SIGSTOP)?);
            assert!(writer.wait_stopped(soon(10))?, "the child is observed stopped");
            let watchdog = Watchdog::start("s7a-self-test", Instant::now() + Duration::from_secs(2))?;
            watchdog.watch(writer.cell())?;
            assert!(!watchdog.fired());
            let status = writer.wait_exit(soon(45)).expect("the watchdog ends the wedged wait");
            assert_eq!(status.signal(), Some(libc::SIGKILL));
            assert!(watchdog.wait_fired(soon(30)));
            let actions = watchdog.actions().join("\n");
            assert!(actions.contains(&format!("pid {pid}")) && actions.contains("KILL"), "{actions}");
            assert_reaped(pid, "the watchdog's stop reaped the child");
            Ok(())
        });
    }
}

s7_test! {
    fn verification_never_reaps_and_a_foreign_reap_is_never_signalled() {
        // After its exit watcher fails, the owner never signals a child something else reaped
        // (ECHILD: its PID may be reused); any other failure is killed and reaped.
        let failure = |errno| process::watch_failure(&std::io::Error::from_raw_os_error(errno));
        assert_eq!(failure(libc::ECHILD), WatchFailure::ReapedElsewhere);
        for errno in [libc::EINVAL, libc::EPERM, libc::EFAULT] {
            assert_eq!(failure(errno), WatchFailure::KillAndReap, "{errno}");
        }
        run_case("non-reaping", |fixture| {
            let mut writer = fixture.spawn_writer("observed", legacy(fixture, "observed"))?;
            writer.wait_listening(soon(30))?;
            let pid = writer.pid();
            assert_eq!(process::observe_child(pid)?, Observed::Running);
            assert!(!reaped(pid));
            // Under the owner's lock nothing else reaps: the child dies and stays a zombie while
            // the verification observes it, twice, without consuming its status.
            writer.cell().while_held(|held| -> HarnessResult<()> {
                assert!(held.signal(libc::SIGKILL)?);
                wait_zombie(pid);
                assert!(!reaped(pid), "a zombie is still an unreaped child");
                assert_eq!(process::observe_child(pid)?, Observed::Exited, "the verification consumed nothing");
                Ok(())
            })?;
            // Released, the owner reaps it and keeps its status.
            let status = writer.wait_exit(soon(10))?;
            assert_eq!(status.signal(), Some(libc::SIGKILL), "only the owner consumed the exit status");
            assert_reaped(pid, "the owner reaped the child");
            assert!(process::owner_of(pid).is_none(), "a reaped child has no owner left to signal it");
            // The exit watcher's waitid fails (injected) while the child runs on. After ECHILD the
            // owner never signals it again, for its PID may have been reused: it is lost. After
            // any other failure the owner kills it and reaps it within a bound.
            let (cwd, logs) = (fixture.root().to_path_buf(), fixture.root().join("logs"));
            let silent = || WriterSpec::self_test_program("sleep", ["infinity"]);
            let lost = WriterProcess::spawn("echild", &silent().inject_watch_error(libc::ECHILD), &cwd, &logs, &SecretSet::default())?;
            let pid = lost.pid();
            let error = lost.wait_exit(soon(10)).expect_err("a lost child has no exit status");
            let observed = process::observe_child(pid)?;
            if observed == Observed::Running {
                // Nothing else will reap it, so the test ends its own child before asserting.
                // SAFETY: it is unreaped (observed running), and its lost owner never signals it.
                assert_eq!(unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) }, 0);
                let mut raw = 0;
                // SAFETY: a blocking reap of this process's own killed child.
                assert_eq!(unsafe { libc::waitpid(pid as libc::pid_t, &mut raw, 0) }, pid as libc::pid_t);
            }
            assert_eq!(observed, Observed::Running, "the lost child was never signalled");
            assert!(error.message().contains("never signalled again"), "{error}");
            assert!(process::owner_of(pid).is_none(), "a lost child has no owner to signal it");
            drop(lost);
            let killed = WriterProcess::spawn("einval", &silent().inject_watch_error(libc::EINVAL), &cwd, &logs, &SecretSet::default())?;
            let status = killed.wait_exit(soon(10))?;
            assert_eq!(status.signal(), Some(libc::SIGKILL), "the owner killed the child it could not watch");
            assert_reaped(killed.pid(), "the owner reaped it");
            Ok(())
        });
    }
}

/// Spawns `spec` on another thread, where its exit watcher fails to start,
/// and returns what the spawn's error names: the child's PID. The spawn
/// returns only after its guard's drop, so a bounded receive bounds the drop.
fn spawn_unwatched(
    fixture: &Fixture,
    label: &'static str,
    spec: WriterSpec,
) -> mpsc::Receiver<Option<u32>> {
    let (cwd, logs) = (fixture.root().to_path_buf(), fixture.root().join("logs"));
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let error = WriterProcess::spawn(
            label,
            &spec.inject_watcher_start_failure(),
            &cwd,
            &logs,
            &SecretSet::default(),
        )
        .expect_err("the watcher failure surfaces");
        assert_eq!(error.kind(), Kind::Process, "{error}");
        assert!(
            error.message().contains("start the exit watcher"),
            "{error}"
        );
        let _ = sender.send(error.pid());
    });
    receiver
}

s7_test! {
    fn unwatched_children_are_reaped_inline_within_a_bound() {
        run_case("unwatched", |fixture| {
            let bound = process::DROP_REAP + process::DROP_DRAIN + Duration::from_secs(5);
            // The exit watcher fails to start: the error returns once the guard has killed the
            // child and reaped it inline. Polled, the reap follows the exit, not the bound.
            let started = Instant::now();
            let receiver = spawn_unwatched(fixture, "unwatched", legacy(fixture, "unwatched"));
            let pid = receiver.recv_timeout(bound).expect("the drop returned within its bounds").expect("it names the child");
            let elapsed = started.elapsed();
            assert!(elapsed < process::DROP_REAP, "the killed child was reaped as it exited: {elapsed:?}");
            assert_reaped(pid, "the guard reaped the unwatched child");
            // A child that outlives its KILL (the first KILL is lost, as for a child the OS cannot
            // kill at once): the drop still returns within its bounds, and the child keeps an
            // owner that reaps it later. The child never touches its output, so closed pipes
            // cannot end it, and only a signal does.
            let started = Instant::now();
            let spec = WriterSpec::self_test_program("sleep", ["infinity"]).inject_lost_kill();
            let receiver = spawn_unwatched(fixture, "unkillable", spec);
            let pid = receiver.recv_timeout(bound).expect("the drop returned within its bounds").expect("it names the child");
            let elapsed = started.elapsed();
            assert!(elapsed >= process::DROP_REAP, "it waited out the reap bound: {elapsed:?}");
            assert!(!reaped(pid), "the child outlived its lost KILL");
            let owner = process::owner_of(pid).expect("an unreaped child keeps its owner");
            let termination = owner.kill(Duration::from_secs(10))?;
            assert!(
                matches!(termination, Termination::AfterKill(status) if status.signal() == Some(libc::SIGKILL)),
                "{termination:?}"
            );
            assert_reaped(pid, "its owner reaped it");
            assert!(process::owner_of(pid).is_none());
            Ok(())
        });
    }
}

s7_test! {
    fn stdout_protocol_holds_for_each_childs_whole_stream() {
        // A child spawned with a capability offers its control port before any data
        // listener; one spawned without never offers one.
        let data = address("127.0.0.1:43210");
        let listening = stdout("LISTENING http://127.0.0.1:43210");
        let mut controlled = StdoutProtocol::for_child(true);
        assert_eq!(controlled.order(), Announcements::ControlFirst);
        let early = controlled.observe(&listening).unwrap_err();
        assert!(early.message().contains("before CONTROL_READY"), "{early}");
        let mut controlled = StdoutProtocol::for_child(true);
        assert_eq!(controlled.observe(&stdout("CONTROL_READY 41234")).unwrap(), StdoutEvent::ControlReady(41234));
        assert_eq!(controlled.observe(&listening).unwrap(), StdoutEvent::Listening(data));
        let mut plain = StdoutProtocol::for_child(false);
        assert_eq!(plain.order(), Announcements::NoControl);
        let unexpected = plain.observe(&stdout("CONTROL_READY 41234")).unwrap_err();
        assert!(unexpected.message().contains("without a control capability"), "{unexpected}");
        assert_eq!(plain.observe(&listening).unwrap(), StdoutEvent::Listening(data));
        assert_eq!(StdoutProtocol::default().order(), Announcements::AnyOrder, "synthetic frames only");
        // Live: the stdout drain validates every frame, also after a wait returned, and both
        // the waits and finish surface a violation anywhere in the stream.
        let gates = scratch("stdout-gates");
        let gate = gates.join("gate");
        let gate_path = CString::new(gate.as_os_str().as_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(gate_path.as_ptr(), 0o600) }, 0);
        let cases = [
            // The second LISTENING is printed only after the first wait returned.
            ("trailing-duplicate", false, r#"printf 'LISTENING http://127.0.0.1:41001\n'; read line < "$0"; printf 'LISTENING http://127.0.0.1:41002\n'"#, "a second LISTENING frame"),
            ("late-control", true, r"printf 'LISTENING http://127.0.0.1:41001\nCONTROL_READY 41002\n'", "before CONTROL_READY"),
            ("unexpected-control", false, r"printf 'CONTROL_READY 41002\nLISTENING http://127.0.0.1:41001\n'", "without a control capability"),
        ];
        for (label, controlled, script, violation) in cases {
            let mut fixture = Fixture::with_options(&format!("stdout-{label}"), no_artifacts()).unwrap();
            let mut spec = WriterSpec::self_test_program("/bin/sh", [OsStr::new("-c"), OsStr::new(script), gate.as_os_str()]);
            if controlled {
                spec = spec.control(&fixture.capability(label).unwrap());
            }
            let mut child = fixture.spawn_writer(label, spec).unwrap();
            let mut opened = None;
            if label == "trailing-duplicate" {
                let port = child.wait_listening(soon(10)).expect("the first LISTENING is valid");
                assert_eq!(port.address(), address("127.0.0.1:41001"));
                // Read and write, so opening never blocks and the line waits for the child.
                let mut gate = std::fs::OpenOptions::new().read(true).write(true).open(&gate).unwrap();
                gate.write_all(b"go\n").unwrap();
                opened = Some(gate);
            }
            child.wait_exit(soon(10)).unwrap();
            assert!(child.handle().drains_done(soon(10)), "{label}");
            drop(opened);
            let error = child.wait_listening(soon(5)).unwrap_err();
            assert_eq!(error.kind(), Kind::Protocol, "{label}: {error}");
            assert!(error.message().contains(violation), "{label}: {error}");
            assert!(child.stdout_violation().unwrap().contains(violation), "{label}");
            let root = fixture.root().to_path_buf();
            let failed = fixture.finish().expect_err("a stdout violation fails the case");
            assert!(failed.message().contains("broke its stdout protocol") && failed.message().contains(violation), "{label}: {failed}");
            let manifest = read_json(&root.join("manifest.json"));
            assert!(manifest["processes"][0]["stdout_violation"].as_str().unwrap().contains(violation), "{label}: {manifest}");
            std::fs::remove_dir_all(&root).unwrap();
        }
        std::fs::remove_dir_all(&gates).unwrap();
    }
}

// 6. CONTROL_READY and announce parsing (synthetic frames only).

s7_test! {
    fn control_ready_frames_parse_strictly() {
        assert_eq!(frames::parse_control_ready("CONTROL_READY 41234").unwrap(), Some(41234));
        assert_eq!(frames::parse_control_ready("CONTROL_READY 1").unwrap(), Some(1));
        assert_eq!(frames::parse_control_ready("CONTROL_READY 65535").unwrap(), Some(65535));
        for other in ["", "LISTENING http://127.0.0.1:1", "control_ready 5", " CONTROL_READY 5", "{\"event\":\"control_bound\"}"] {
            assert_eq!(frames::parse_control_ready(other).unwrap(), None, "{other:?}");
        }
        for refused in [
            "CONTROL_READY",
            "CONTROL_READY ",
            "CONTROL_READY 0",
            "CONTROL_READY 65536",
            "CONTROL_READY 4294967297",
            "CONTROL_READY  1",
            "CONTROL_READY 1 ",
            "CONTROL_READY +1",
            "CONTROL_READY -1",
            "CONTROL_READY 01",
            "CONTROL_READY 1a",
            "CONTROL_READY 0x10",
            "CONTROL_READY\t5",
            "CONTROL_READY_PORT 5",
        ] {
            assert_eq!(frames::parse_control_ready(refused).unwrap_err().kind(), Kind::Protocol, "{refused:?}");
        }
    }
}

s7_test! {
    fn control_ready_is_recognized_anywhere_in_stdout_once_per_child() {
        let data = address("127.0.0.1:43210");
        let mut protocol = StdoutProtocol::default();
        assert_eq!(protocol.observe(&stdout("vlite-server starting")).unwrap(), StdoutEvent::Other);
        assert_eq!(protocol.observe(&stdout("CONTROL_READY 41234")).unwrap(), StdoutEvent::ControlReady(41234));
        assert_eq!(protocol.observe(&stdout("LISTENING http://127.0.0.1:43210")).unwrap(), StdoutEvent::Listening(data));
        assert_eq!((protocol.control_port(), protocol.data_address()), (Some(41234), Some(data)));
        assert_eq!(
            protocol.observe(&stdout("CONTROL_READY 41235")).unwrap_err().kind(),
            Kind::Protocol,
            "one control port per child"
        );
        // After LISTENING too, but never on the data port.
        let mut late = StdoutProtocol::default();
        late.observe(&stdout("LISTENING http://127.0.0.1:43210")).unwrap();
        assert_eq!(late.observe(&stdout("CONTROL_READY 41234")).unwrap(), StdoutEvent::ControlReady(41234));
        let mut same = StdoutProtocol::default();
        same.observe(&stdout("LISTENING http://127.0.0.1:43210")).unwrap();
        assert_eq!(same.observe(&stdout("CONTROL_READY 43210")).unwrap_err().kind(), Kind::Protocol);
        // A truncated or unterminated CONTROL_READY is never trusted.
        let mut truncated = stdout("CONTROL_READY 41234");
        truncated.truncated = true;
        assert_eq!(StdoutProtocol::default().observe(&truncated).unwrap_err().kind(), Kind::Protocol);
        let mut partial = stdout("CONTROL_READY 4");
        partial.terminated = false;
        assert_eq!(StdoutProtocol::default().observe(&partial).unwrap_err().kind(), Kind::Protocol);
        // Through the bounded reader, mid-stream.
        let raw = b"banner\nCONTROL_READY 41234\nLISTENING http://127.0.0.1:43210\n";
        let mut reader = FrameReader::new(Stream::Stdout, &raw[..], frames::MAX_FRAME);
        let mut protocol = StdoutProtocol::default();
        let mut events = Vec::new();
        while let Some(frame) = reader.next_frame().unwrap() {
            events.push(protocol.observe(&frame).unwrap());
        }
        assert_eq!(events, [StdoutEvent::Other, StdoutEvent::ControlReady(41234), StdoutEvent::Listening(data)]);
    }
}

s7_test! {
    fn announced_attempt_parses_into_an_exact_site() {
        let expected = AttemptExpectation {
            tenant: "s7-scope".into(),
            epoch: 2,
        };
        let nonce = "0123456789abcdef0123456789abcdef";
        let reply = format!(r#"{{"tenant":"s7-scope","attempt":"{nonce}","epoch":2,"request":null}}"#);
        let site = frames::parse_announced_site(&reply, &expected).unwrap();
        assert_eq!(
            (site.tenant.as_str(), site.attempt.as_str(), site.epoch, site.request.is_none()),
            ("s7-scope", nonce, 2, true)
        );
        let refused = [
            "null".to_owned(),
            "{}".to_owned(),
            "[]".to_owned(),
            "not json".to_owned(),
            reply.replace(r#","request":null"#, ""),
            reply.replace(r#""request":null"#, r#""request":null,"extra":1"#),
            reply.replace(r#""request":null"#, r#""request":"4242-7""#),
            reply.replace(nonce, &nonce.to_uppercase()),
            reply.replace(nonce, &nonce[1..]),
            reply.replace(nonce, &"0".repeat(32)),
            reply.replace(nonce, "0123456789abcdef0123456789abcdeg"),
            reply.replace(r#""epoch":2"#, r#""epoch":0"#),
            reply.replace(r#""epoch":2"#, r#""epoch":3"#),
            reply.replace(r#""epoch":2"#, r#""epoch":"2""#),
            reply.replace(r#""epoch":2"#, r#""epoch":-2"#),
            reply.replace(r#""epoch":2"#, r#""epoch":2.0"#),
            reply.replace("s7-scope", "other-scope"),
        ];
        for text in &refused {
            assert_eq!(frames::parse_announced_site(text, &expected).unwrap_err().kind(), Kind::Protocol, "{text}");
        }
        // The journal's attempt_announced frame carries the same site.
        let site_json = format!(r#"{{"attempt":"{nonce}","epoch":2,"request":null,"tenant":"s7-scope"}}"#);
        let journal = format!(
            r#"{{"command":null,"detail":{site_json},"event":"attempt_announced","id":null,"pid":4242,"run":"s7-run","schema":"vlite.ha-control/1","site":{site_json}}}"#
        );
        let event = frames::parse_journal_frame(&journal, "s7-run", 4242).unwrap().unwrap();
        assert_eq!(event.event, "attempt_announced");
        assert_eq!(frames::announced_site(&event, &expected).unwrap().attempt, nonce);
        for (text, run, pid) in [
            (journal.clone(), "other-run", 4242),
            (journal.clone(), "s7-run", 4243),
            (journal.replace("vlite.ha-control/1", "vlite.ha-control/2"), "s7-run", 4242),
            (journal.replace(r#""event":"attempt_announced""#, r#""event":"""#), "s7-run", 4242),
            (journal.replace(r#""id":null,"#, ""), "s7-run", 4242),
            (journal.replace(r#""id":null"#, r#""id":"1""#), "s7-run", 4242),
        ] {
            assert_eq!(frames::parse_journal_frame(&text, run, pid).unwrap_err().kind(), Kind::Protocol, "{text}");
        }
        for other in [r#"{"event":"request","request_id":"4242-1"}"#, "plain text", ""] {
            assert!(frames::parse_journal_frame(other, "s7-run", 4242).unwrap().is_none(), "{other}");
        }
        let attached = frames::parse_journal_frame(&journal.replace("attempt_announced", "authority_attached"), "s7-run", 4242)
            .unwrap()
            .unwrap();
        assert_eq!(frames::announced_site(&attached, &expected).unwrap_err().kind(), Kind::Protocol);
    }
}

// S7b. The control client: spawn with VLITE_HA_CONTROL, CONTROL_READY and
// token authentication, the go gate, bounded wait-attempt timeouts, a
// startup refusal before any announcement, the journal as evidence, and
// recorded stops. Arm, continue and release run end to end first in R02.

s7_test! {
    fn control_session_spawns_with_only_the_capability_path_and_control_ready_first() {
        run_case("control-spawn", |fixture| {
            let (capability, mut writer, mut control) = controlled(fixture, "spawn")?;
            let database = fixture.root().join("spawn.vlite");
            assert_eq!(control.run(), capability.run());
            // The child's initial environment names the capability by path, as its only
            // VLITE_ variable; neither it nor argv holds the token.
            let environ = std::fs::read(format!("/proc/{}/environ", writer.pid())).unwrap();
            let expected = [b"VLITE_HA_CONTROL=".as_slice(), capability.path().as_os_str().as_bytes()].concat();
            let vlite: Vec<&[u8]> = environ
                .split(|&byte| byte == 0)
                .filter(|variable| variable.starts_with(b"VLITE_"))
                .collect();
            assert_eq!(vlite, [expected.as_slice()]);
            let cmdline = std::fs::read(format!("/proc/{}/cmdline", writer.pid())).unwrap();
            assert!(!holds_token(&environ, &capability.token_hex()) && !holds_token(&cmdline, &capability.token_hex()));
            // CONTROL_READY is its first stdout frame, and the startup holds before the database.
            let first = writer.ring().frames.into_iter().find(|frame| frame.stream == Stream::Stdout).expect("a stdout frame");
            assert_eq!((first.seq, first.text), (1, format!("CONTROL_READY {}", control.port())));
            assert!(!database.exists(), "the go gate holds the startup before the database");
            let bound = writer.journal_event(soon(10), |event| event.event == "control_bound")?;
            assert_eq!((bound.detail, bound.site), (json!({"port": control.port()}), Value::Null));
            // A child has one client, and a child without a capability has none.
            assert_eq!(writer.wait_control(soon(1)).unwrap_err().kind(), Kind::Control);
            let mut plain = fixture.spawn_writer("plain", legacy(fixture, "plain"))?;
            assert_eq!(plain.wait_control(soon(1)).unwrap_err().kind(), Kind::Control);
            control.go()?;
            let port = writer.wait_listening(soon(30))?;
            assert_ne!(port.address().port(), control.port());
            assert_eq!(port.call(&RequestSpec::get("/health"), soon(10))?.status, 200);
            assert!(database.is_file());
            Ok(())
        });
    }
}

s7_test! {
    fn control_token_authenticates_and_a_wrong_token_or_run_is_refused() {
        run_case("control-auth", |fixture| {
            let (capability, mut writer, mut control) = controlled(fixture, "auth")?;
            let other = fixture.capability("auth-other")?;
            assert_eq!(remote_code(raw_client(&control, capability.run(), other.token_hex()).go()), "unauthorized");
            assert_eq!(remote_code(raw_client(&control, other.run(), capability.token_hex()).go()), "run_mismatch");
            let events = writer.journal_until(soon(10), |events| {
                events.iter().any(|event| event.event == "authentication_refused")
                    && events.iter().any(|event| event.event == "ownership_refused")
            })?;
            let unauthorized = events.iter().find(|event| event.event == "authentication_refused").unwrap();
            assert_eq!(unauthorized.detail["supplied_run"], capability.run().as_str());
            assert_eq!(unauthorized.command["op"], "go");
            let foreign = events.iter().find(|event| event.event == "ownership_refused").unwrap();
            assert_eq!(foreign.detail["supplied_run"], other.run().as_str());
            assert!(!events.iter().any(|event| event.event == "command_received"), "a refused request reaches no command");
            assert!(!events.iter().any(|event| event.event == "go_gate"), "neither refusal opened the gate");
            // Neither refusal used up the one-shot go: the capability's run and token open it.
            control.go()?;
            writer.wait_listening(soon(30))?;
            let gate = writer.journal_event(soon(10), |event| event.event == "go_gate")?;
            assert_eq!(gate.detail, json!({"ok": true}));
            assert_eq!(writer.secret_hits(), 0);
            Ok(())
        });
    }
}

s7_test! {
    fn go_gate_holds_startup_until_go_and_go_is_one_shot() {
        run_case("go-gate", |fixture| {
            let (capability, mut writer, mut control) = controlled(fixture, "gate")?;
            let database = fixture.root().join("gate.vlite");
            let raw = raw_client(&control, capability.run(), capability.token_hex());
            // Before go the server refuses every other command, and the harness sends none.
            assert_eq!(remote_code(raw.wait_attempt(1000)), "not_started");
            let early = control.wait_attempt(&no_attempt(), soon(5)).unwrap_err();
            assert_eq!((early.kind(), early.code()), (Kind::Control, None), "{early}");
            assert!(early.message().contains("before go"), "{early}");
            let stdout: Vec<String> = writer.ring().frames.into_iter().filter(|frame| frame.stream == Stream::Stdout).map(|frame| frame.text).collect();
            assert_eq!(stdout, [format!("CONTROL_READY {}", control.port())], "nothing but CONTROL_READY before go");
            assert!(!database.exists());
            control.go()?;
            let port = writer.wait_listening(soon(30))?;
            assert_eq!(port.call(&RequestSpec::get("/health"), soon(10))?.status, 200);
            assert!(database.is_file());
            // go is one-shot: the harness refuses a second without sending it, and the server
            // refuses one too.
            let again = control.go().unwrap_err();
            assert_eq!((again.kind(), again.code()), (Kind::Control, None), "{again}");
            assert!(again.message().contains("one-shot"), "{again}");
            assert_eq!(remote_code(raw.go()), "conflict");
            let events = writer.journal_until(soon(10), |events| count(events, "command_completed", "go") == 2)?;
            assert_eq!(count(&events, "command_received", "go"), 2, "one go from the harness and one raw");
            let completed: Vec<&Value> = events
                .iter()
                .filter(|event| event.event == "command_completed" && event.command["op"] == "go")
                .map(|event| &event.detail)
                .collect();
            assert_eq!(completed[0], &json!({"ok": true, "result": null}));
            assert_eq!(completed[1]["code"], "conflict");
            assert_eq!(events.iter().filter(|event| event.event == "go_gate").count(), 1);
            Ok(())
        });
    }
}

s7_test! {
    fn wait_attempt_is_bounded_and_times_out_without_an_announcement() {
        // The budget sent is what is left of the deadline, never more than the server's 30 s
        // bound, and less than a millisecond is never sent.
        let now = Instant::now();
        for (left, sent) in [
            (Duration::from_secs(100), Some(30_000)),
            (Duration::from_secs(30), Some(30_000)),
            (Duration::from_millis(29_999), Some(29_999)),
            (Duration::from_millis(1_500), Some(1_500)),
            (Duration::from_millis(1), Some(1)),
            (Duration::from_micros(999), None),
            (Duration::ZERO, None),
        ] {
            assert_eq!(control::wait_budget(now + left, now), sent, "{left:?}");
        }
        assert_eq!(control::wait_budget(now, now + Duration::from_secs(1)), None);
        assert_eq!(control::SERVER_WAIT_MAX, Duration::from_secs(30));
        assert!(control::CLIENT_DEADLINE > control::SERVER_WAIT_MAX && control::CLIENT_DEADLINE <= Duration::from_secs(60));
        run_case("wait-attempt", |fixture| {
            let (_capability, mut writer, mut control) = controlled(fixture, "wait")?;
            control.go()?;
            let port = writer.wait_listening(soon(30))?;
            // A legacy writer announces no attempt: the server's bounded wait answers timeout.
            let started = Instant::now();
            let timed_out = control.wait_attempt(&no_attempt(), Instant::now() + Duration::from_millis(1500)).unwrap_err();
            let waited = started.elapsed();
            assert_eq!((timed_out.kind(), timed_out.code()), (Kind::Control, Some("timeout")), "{timed_out}");
            assert!(waited >= Duration::from_millis(1400) && waited < Duration::from_secs(15), "{waited:?}");
            // A timeout does not fail the run: the next bounded wait times out the same way.
            let again = control.wait_attempt(&no_attempt(), Instant::now() + Duration::from_millis(300)).unwrap_err();
            assert_eq!(again.code(), Some("timeout"), "{again}");
            // A passed deadline, and continue or arm without an announced attempt, are refused here.
            let late = control.wait_attempt(&no_attempt(), Instant::now()).unwrap_err();
            assert_eq!((late.kind(), late.code()), (Kind::Control, None), "{late}");
            let early_continue = control.continue_attempt().unwrap_err();
            assert_eq!((early_continue.kind(), early_continue.code()), (Kind::Control, None), "{early_continue}");
            let early_arm = control.arm(BarrierPoint::BeforeHeadCas, BarrierScope::Attempt, NonZeroU32::MIN).unwrap_err();
            assert_eq!((early_arm.kind(), early_arm.code()), (Kind::Control, None), "{early_arm}");
            let last = control.wait_attempt(&no_attempt(), Instant::now() + Duration::from_millis(200)).unwrap_err();
            assert_eq!(last.code(), Some("timeout"), "{last}");
            let events = writer.journal_until(soon(10), |events| count(events, "command_completed", "wait-attempt") == 3)?;
            let sent: Vec<u64> = events
                .iter()
                .filter(|event| event.event == "command_received" && event.command["op"] == "wait-attempt")
                .map(|event| event.command["timeout_ms"].as_u64().unwrap())
                .collect();
            assert_eq!(sent.len(), 3, "only the three bounded waits were sent: {sent:?}");
            assert!(sent[0] > 1000 && sent[0] <= 1500 && sent[1] <= 300 && sent[2] <= 200, "{sent:?}");
            for completed in events.iter().filter(|event| event.event == "command_completed" && event.command["op"] == "wait-attempt") {
                assert_eq!(completed.detail["code"], "timeout", "{:?}", completed.detail);
            }
            for op in ["continue", "arm"] {
                assert_eq!(count(&events, "command_received", op), 0, "{op} was never sent");
            }
            assert!(!events.iter().any(|event| event.event == "attempt_announced"));
            assert_eq!(port.call(&RequestSpec::get("/health"), soon(10))?.status, 200, "the writer still serves");
            Ok(())
        });
    }
}

s7_test! {
    fn refusal_before_announce_surfaces_through_the_client() {
        run_case("refusal", |fixture| {
            // The real `authority init`, for a disposable writer: E=1 and no archived base.
            let files = fixture.authority_files("base")?;
            let created = fixture.init_authority("authority-init", &files, WriterProfile::DisposableV1)?;
            assert_eq!((created["epoch"].as_u64(), created["phase"].as_str()), (Some(1), Some("recovering")));
            assert_eq!((&created["base"], &created["writer_present"]), (&Value::Null, &json!(false)));
            assert_eq!(created["writer_profile"], "disposable-v1");
            assert_eq!((created["scope_id"].as_str(), created["lineage"].as_str()), (Some(files.scope_id.as_str()), Some(files.lineage.as_str())));
            let capability = fixture.capability("refusal")?;
            let spec = files.disposable().control(&capability);
            let args: Vec<String> = spec.args().iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
            for pair in [["--writer-profile", "disposable-v1"], ["--serve-mode", "writer"], ["--bind", "127.0.0.1:0"]] {
                assert!(args.windows(2).any(|window| window == pair), "{args:?}");
            }
            assert!(!args.iter().any(|arg| arg == "--create-if-missing"), "no database is created: {args:?}");
            assert_eq!(spec.env(), [(OsString::from("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE"), files.key.clone().into_os_string())]);
            // C2d: the start takes its root's generated capacity file, which the fixture adds at spawn.
            assert_eq!(spec.needs_capacity(), Some(files.image_root.as_path()));
            let mut writer = fixture.spawn_writer("refusal", spec)?;
            let mut control = writer.wait_control(soon(30))?;
            let expected = AttemptExpectation {
                tenant: files.scope_id.clone(),
                epoch: 2,
            };
            let refused = match control.go() {
                Ok(()) => control.wait_attempt(&expected, soon(30)).expect_err("no attempt is announced without a base"),
                // The child can refuse and exit before go's own reply is written.
                Err(error) => error,
            };
            assert_eq!(refusals::reported(&refused), WRITER_IMAGE_BASE_MISSING.expected(), "{refused}");
            assert_eq!(refused.pid(), Some(writer.pid()));
            let status = writer.exit_status()?.expect("the refusing child was reaped");
            assert_eq!(status.code(), Some(1), "{status:?}");
            let line = writer.refusal().expect("its refusal line");
            assert!(line.error.starts_with(&format!("{}: ", WRITER_IMAGE_BASE_MISSING.code)), "{line:?}");
            // It refused after go and before any attempt: nothing announced, served or allocated.
            let events = writer.journal_events();
            assert!(events.iter().any(|event| event.event == "go_gate" && event.detail == json!({"ok": true})));
            assert!(!events.iter().any(|event| matches!(event.event.as_str(), "attempt_announced" | "continue_gate" | "authority_attached")));
            assert!(!writer.ring().frames.iter().any(|frame| frame.stream == Stream::Stdout && frame.text.starts_with("LISTENING")));
            // It passed C2d's capacity checks, which open the volume's capacity ledger (C1), and
            // allocated no attempt directory.
            assert_eq!(entry_names(&files.image_root), ["capacity-v1"], "only the capacity ledger");
            assert!(writer.journal_violations().is_empty(), "{:?}", writer.journal_violations());
            // The authority is exactly as created.
            assert_eq!(fixture.show_authority("authority-show", &files)?, created);
            Ok(())
        });
    }
}

s7_test! {
    fn control_journal_is_captured_into_evidence() {
        let artifacts = scratch("control-journal");
        let mut fixture = Fixture::with_options("control-journal", artifacts_at(&artifacts)).unwrap();
        let (capability, mut writer, mut control) = controlled(&mut fixture, "journal").unwrap();
        control.go().unwrap();
        writer.wait_listening(soon(30)).unwrap();
        let pid = writer.pid();
        // TERM passes the control's shutdown park point, which the journal records.
        let termination = writer.terminate(Duration::from_secs(20), Duration::from_secs(10)).unwrap();
        assert!(matches!(termination, Termination::AfterTerm(_)), "{termination:?}");
        let events = writer.journal_events();
        for expected in ["control_bound", "command_received", "command_completed", "go_gate", "park_point_entered", "park_point_completed"] {
            assert!(events.iter().any(|event| event.event == expected), "{expected}: {events:?}");
        }
        assert!(writer.journal_violations().is_empty(), "{:?}", writer.journal_violations());
        let retained = fixture.fail("S7b self-test: the control journal is evidence");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        let artifact = retained.artifact.clone().expect("an artifact copy");
        for tree in [&retained.root, &artifact] {
            let log = std::fs::read_to_string(tree.join("logs/journal.control.jsonl")).unwrap();
            let parsed: Vec<JournalEvent> = log
                .lines()
                .map(|line| frames::parse_journal_frame(line, capability.run().as_str(), pid).unwrap().expect("a journal frame"))
                .collect();
            assert_eq!(parsed, events, "{}", tree.display());
        }
        let manifest = read_json(&artifact.join("manifest.json"));
        let process = &manifest["processes"][0];
        assert_eq!(process["label"], "journal");
        assert_eq!(process["logs"], json!(["logs/journal.stdout.log", "logs/journal.stderr.log", "logs/journal.control.jsonl"]));
        assert_eq!((&process["stopped"], &process["refusal"], &process["violations"]), (&json!("term"), &Value::Null, &json!([])));
        let summary = &process["control"];
        assert_eq!(summary["run"], capability.run().as_str());
        assert_eq!(summary["port"], control.port());
        assert_eq!((&summary["go"], &summary["attempt"], &summary["barriers"]), (&json!(true), &Value::Null, &json!([])));
        let logged = writer.events_after_exit().unwrap().len();
        assert_eq!(
            summary["journal"],
            json!({"events": events.len(), "dropped": 0, "log_events": logged, "log_missed": 0, "closed": true, "log": "logs/journal.control.jsonl"})
        );
        for file in files(&artifact) {
            assert!(!holds_token(&std::fs::read(&file).unwrap(), &capability.token_hex()), "{}", file.display());
        }
        std::fs::remove_dir_all(&retained.root).unwrap();
        std::fs::remove_dir_all(&artifacts).unwrap();
    }
}

s7_test! {
    fn terminate_and_kill_reap_and_record_the_exit_status() {
        let mut fixture = Fixture::with_options("exit-status", no_artifacts()).unwrap();
        let mut killed = fixture.spawn_writer("killed", legacy(&fixture, "killed")).unwrap();
        killed.wait_listening(soon(30)).unwrap();
        let killed_pid = killed.pid();
        assert_eq!((killed.exit_status().unwrap(), killed.stopped()), (None, None));
        let termination = killed.kill(Duration::from_secs(10)).unwrap();
        let Termination::AfterKill(status) = termination else {
            panic!("KILL ends a live child: {termination:?}");
        };
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert_reaped(killed_pid, "kill reaps");
        assert_eq!((killed.exit_status().unwrap(), killed.stopped()), (Some(status), Some(termination)));
        assert!(killed.handle().drains_done(Instant::now()), "kill returns with complete logs");
        // Once reaped, every stop reports that status, and the first stop stays recorded.
        assert_eq!(killed.kill(Duration::from_secs(1)).unwrap(), Termination::AlreadyExited(status));
        assert_eq!(killed.terminate(Duration::from_secs(1), Duration::from_secs(1)).unwrap(), Termination::AlreadyExited(status));
        assert_eq!(killed.stopped(), Some(termination));
        let mut termed = fixture.spawn_writer("termed", legacy(&fixture, "termed")).unwrap();
        termed.wait_listening(soon(30)).unwrap();
        let termed_pid = termed.pid();
        let termination = termed.terminate(Duration::from_secs(20), Duration::from_secs(10)).unwrap();
        let Termination::AfterTerm(term_status) = termination else {
            panic!("a live writer stops on TERM: {termination:?}");
        };
        assert_reaped(termed_pid, "terminate reaps");
        assert_eq!((termed.exit_status().unwrap(), termed.stopped()), (Some(term_status), Some(termination)));
        // A child that exited by itself: an operator command without a verb.
        let exited = fixture.spawn_writer("exited", WriterSpec::tool(["authority"])).unwrap();
        let exit = exited.wait_exit(soon(30)).unwrap();
        assert_eq!(exit.code(), Some(1));
        let retained = fixture.fail("S7b self-test: stops and exit statuses are evidence");
        assert!(retained.problems.is_empty(), "{:?}", retained.problems);
        let manifest = read_json(&retained.root.join("manifest.json"));
        let entry = |label: &str| {
            manifest["processes"].as_array().unwrap().iter().find(|process| process["label"] == label).unwrap().clone()
        };
        assert_eq!((&entry("killed")["stopped"], &entry("killed")["exit"]), (&json!("kill"), &json!({"code": null, "signal": libc::SIGKILL})));
        assert_eq!(
            (&entry("termed")["stopped"], &entry("termed")["exit"]),
            (&json!("term"), &json!({"code": term_status.code(), "signal": term_status.signal()}))
        );
        let exited_entry = entry("exited");
        assert_eq!((&exited_entry["stopped"], &exited_entry["exit"]), (&json!("already-exited"), &json!({"code": 1, "signal": null})));
        assert_eq!((&exited_entry["refusal"]["code"], &exited_entry["refusal"]["status"]), (&Value::Null, &Value::Null));
        assert!(exited_entry["refusal"]["error"].as_str().unwrap().starts_with("invalid_arguments: "), "{exited_entry}");
        assert_eq!(exited_entry["control"], Value::Null);
        let signals = ["killed", "termed", "exited"].map(|label| entry(label)["signals"].clone());
        assert_eq!(signals, [json!(["KILL"]), json!(["TERM"]), json!([])], "the signals each child was sent");
        std::fs::remove_dir_all(&retained.root).unwrap();
    }
}

s7_test! {
    fn startup_refusal_lines_parse_strictly() {
        let typed = r#"{"code":"writer_image_base_missing","error":"writer_image_base_missing: the writer authority names no archived base","status":409}"#;
        let refusal = frames::parse_refusal_line(typed).unwrap().unwrap();
        assert_eq!((refusal.code.as_deref(), refusal.status), (Some("writer_image_base_missing"), Some(409)));
        assert_eq!(refusal.error, "writer_image_base_missing: the writer authority names no archived base");
        let reordered = frames::parse_refusal_line(r#"{"status":507,"error":"writer_image_space_insufficient: full","code":"writer_image_space_insufficient"}"#);
        assert_eq!(reordered.unwrap().unwrap().status, Some(507));
        let untyped = frames::parse_refusal_line(r#"{"error":"internal error: the runtime stopped"}"#).unwrap().unwrap();
        assert_eq!((untyped.code, untyped.status), (None, None));
        for other in [
            "",
            "plain text",
            "[1]",
            "{}",
            r#"{"event":"startup_or_shutdown_failure","message":"writer_fenced: x"}"#,
            r#"{"error":"x","event":"y"}"#,
            r#"{"code":"writer_fenced","status":409}"#,
            r#"{"command":null,"detail":null,"event":"go_gate","id":null,"pid":1,"run":"r","schema":"vlite.ha-control/1","site":null}"#,
        ] {
            assert_eq!(frames::parse_refusal_line(other).unwrap(), None, "{other}");
        }
        for refused in [
            r#"{"code":"writer_fenced","error":"writer_fenced: x"}"#,
            r#"{"error":"writer_fenced: x","status":409}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced: x","status":99}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced: x","status":600}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced: x","status":"409"}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced: x","status":409.5}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced: x","status":-409}"#,
            r#"{"code":"Writer_fenced","error":"Writer_fenced: x","status":409}"#,
            r#"{"code":"","error":": x","status":409}"#,
            r#"{"code":"writer fenced","error":"writer fenced: x","status":409}"#,
            r#"{"code":7,"error":"7: x","status":409}"#,
            r#"{"code":"writer_fenced","error":"writer_claimed: x","status":409}"#,
            r#"{"code":"writer_fenced","error":"writer_fencedx: x","status":409}"#,
            r#"{"code":"writer_fenced","error":"writer_fenced","status":409}"#,
            r#"{"code":"writer_fenced","error":"","status":409}"#,
            r#"{"code":"writer_fenced","error":7,"status":409}"#,
            r#"{"error":""}"#,
            r#"{"error":null}"#,
        ] {
            assert_eq!(frames::parse_refusal_line(refused).unwrap_err().kind(), Kind::Protocol, "{refused}");
        }
    }
}

s7_test! {
    /// Every startup refusal the rows assert is one the server types: the
    /// line the binary prints for it (`WriterAuthority::refusal_line`)
    /// carries exactly that code and status, and the strict parser reads it
    /// back unchanged.
    fn row_refusals_match_the_servers_refusal_lines() {
        let mut codes = HashSet::new();
        for refusal in ROW_REFUSALS {
            assert!(codes.insert(refusal.code), "{refusal:?} is listed twice");
            let error = format!("{}: a startup refusal a row asserts", refusal.code);
            let line = WriterAuthority::refusal_line(&error);
            assert_eq!(line, json!({"code": refusal.code, "error": error, "status": refusal.status}), "{refusal:?}");
            let parsed = frames::parse_refusal_line(&line.to_string()).unwrap().expect("a refusal line");
            assert_eq!(
                (parsed.code.as_deref(), parsed.status, parsed.error.as_str()),
                (Some(refusal.code), Some(refusal.status), error.as_str())
            );
        }
    }
}

s7_test! {
    fn stderr_capture_validates_journal_frames_and_keeps_one_refusal() {
        let run = RunId::new("s7-capture-1").unwrap();
        let journal = |event: &str, run: &str, pid: u32| {
            format!(
                r#"{{"command":null,"detail":null,"event":"{event}","id":null,"pid":{pid},"run":"{run}","schema":"vlite.ha-control/1","site":null}}"#
            )
        };
        let frame = |seq: u64, text: String| Frame {
            stream: Stream::Stderr,
            seq,
            text,
            truncated: false,
            terminated: true,
        };
        let capture = Capture::new(Some(run.clone()), 4242, None);
        capture.observe(&frame(1, journal("control_bound", "s7-capture-1", 4242)));
        capture.observe(&frame(2, r#"{"event":"request","request_id":"4242-1"}"#.into()));
        capture.observe(&frame(3, journal("go_gate", "other-run", 4242)));
        capture.observe(&frame(4, journal("go_gate", "s7-capture-1", 4243)));
        let mut cut = frame(5, journal("go_gate", "s7-capture-1", 4242));
        cut.truncated = true;
        capture.observe(&cut);
        let mut unterminated = frame(6, journal("go_gate", "s7-capture-1", 4242));
        unterminated.terminated = false;
        capture.observe(&unterminated);
        capture.observe(&frame(7, r#"{"code":"writer_fenced","error":"writer_fenced: fenced","status":409}"#.into()));
        capture.observe(&frame(8, r#"{"code":"writer_fenced","error":"writer_fenced: again","status":409}"#.into()));
        capture.observe(&frame(9, r#"{"code":"Bad","error":"Bad: x","status":409}"#.into()));
        capture.observe(&frame(10, journal("go_gate", "s7-capture-1", 4242)));
        let events: Vec<String> = capture.events().into_iter().map(|event| event.event).collect();
        assert_eq!(events, ["control_bound", "go_gate"], "only this run's and child's complete frames");
        let violations = capture.violations();
        assert_eq!(violations.len(), 6, "{violations:#?}");
        for seq in [3, 4, 5, 6, 8, 9] {
            assert!(violations.iter().any(|violation| violation.starts_with(&format!("stderr frame {seq}:"))), "{seq}: {violations:#?}");
        }
        assert_eq!(capture.refusal().map(|refusal| refusal.error), Some("writer_fenced: fenced".into()), "the first refusal line is kept");
        // A child without a capability prints no journal frame.
        let plain = Capture::new(None, 4242, None);
        plain.observe(&frame(1, journal("control_bound", "s7-capture-1", 4242)));
        assert!(plain.events().is_empty());
        assert_eq!(plain.violations().len(), 1, "{:?}", plain.violations());
        // A wait ends at its deadline, and at once when stderr closed without the events.
        assert!(capture.until(Instant::now(), |events| events.len() == 2).is_some());
        assert!(capture.until(Instant::now(), |events| events.len() == 3).is_none());
        capture.close();
        let started = Instant::now();
        assert!(capture.until(soon(30), |events| events.len() == 3).is_none());
        assert!(started.elapsed() < Duration::from_secs(5), "a closed capture never waits out its deadline");
        // The journal is bounded.
        let bounded = Capture::new(Some(run), 4242, None);
        for seq in 1..=(capture::MAX_EVENTS as u64 + 3) {
            bounded.observe(&frame(seq, journal("command_received", "s7-capture-1", 4242)));
        }
        assert_eq!(bounded.events().len(), capture::MAX_EVENTS);
        assert_eq!(bounded.summary()["dropped"], 3);
    }
}

s7_test! {
    fn barrier_arming_checks_scope_and_order_before_sending() {
        let names: Vec<&str> = BarrierPoint::ALL.iter().map(|barrier| barrier.name()).collect();
        assert_eq!(
            names,
            [
                "before-head-cas",
                "after-final-authority-check-before-ack",
                "after-restore-before-claim",
                "after-claim-before-first-head",
                "after-first-head-before-ready",
                "after-upload-before-response",
                "before-new-write-admission",
                "after-commit-check-before-local-mutation",
                "before-local-flush",
                "before-backup-state-write",
                "during-restore-replay",
            ],
            "S2d's barriers, in the order of its parse_barrier"
        );
        let request: Vec<&str> = BarrierPoint::ALL.iter().filter(|barrier| barrier.request_scoped()).map(|barrier| barrier.name()).collect();
        assert_eq!(
            request,
            ["after-final-authority-check-before-ack", "before-new-write-admission", "after-commit-check-before-local-mutation", "before-local-flush"]
        );
        let startup: Vec<&str> = BarrierPoint::ALL.iter().filter(|barrier| barrier.before_continue()).map(|barrier| barrier.name()).collect();
        assert_eq!(
            startup,
            ["after-restore-before-claim", "after-claim-before-first-head", "after-first-head-before-ready", "during-restore-replay"]
        );
        let pid = 4242;
        let request = |id: &str| BarrierScope::Request(id.into());
        for (barrier, scope, continued) in [
            (BarrierPoint::AfterRestoreBeforeClaim, BarrierScope::Attempt, false),
            (BarrierPoint::DuringRestoreReplay, BarrierScope::Attempt, false),
            (BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, false),
            (BarrierPoint::BeforeHeadCas, BarrierScope::Attempt, true),
            (BarrierPoint::BeforeBackupStateWrite, BarrierScope::Attempt, true),
            (BarrierPoint::BeforeLocalFlush, request("4242-3"), true),
            (BarrierPoint::BeforeNewWriteAdmission, request("4242-1"), false),
            (BarrierPoint::AfterFinalAuthorityCheckBeforeAck, request("4242-18446744073709551615"), true),
        ] {
            assert!(control::check_arm(barrier, &scope, continued, pid).is_ok(), "{barrier:?} {scope:?} {continued}");
        }
        let mut refused = vec![
            (BarrierPoint::AfterRestoreBeforeClaim, BarrierScope::Attempt, true),
            (BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, true),
            (BarrierPoint::AfterFirstHeadBeforeReady, BarrierScope::Attempt, true),
            (BarrierPoint::DuringRestoreReplay, BarrierScope::Attempt, true),
            (BarrierPoint::BeforeLocalFlush, BarrierScope::Attempt, false),
            (BarrierPoint::AfterCommitCheckBeforeLocalMutation, BarrierScope::Attempt, true),
            (BarrierPoint::BeforeHeadCas, request("4242-3"), true),
            (BarrierPoint::AfterRestoreBeforeClaim, request("4242-1"), false),
        ];
        for id in ["4243-3", "4242-0", "4242-03", "4242-", "-3", "4242-3-1", "4242-+3", "x-3", "", "4242", "4242-123456789012345678901"] {
            refused.push((BarrierPoint::BeforeLocalFlush, request(id), true));
        }
        for (barrier, scope, continued) in refused {
            let error = control::check_arm(barrier, &scope, continued, pid).unwrap_err();
            assert_eq!((error.kind(), error.code()), (Kind::Control, None), "{barrier:?} {scope:?} {continued}: {error}");
        }
    }
}

// The writer-image capacity file (decision 24(d)): generated from the
// binary's own probe, and checked before it is written.

/// A line of `writer-image-probe`'s output, as a value.
fn probe_value(measured: &str, available_bytes: u64) -> Value {
    json!({
        "schema": capacity::MEASUREMENT_SCHEMA,
        "platform": {"os": "testos", "architecture": "testarch", "filesystem": "0xabc", "binary_sha256": "b".repeat(64)},
        "volume": {"measured": measured, "total_bytes": 1u64 << 42, "available_bytes": available_bytes, "total_inodes": 1_000_000, "available_inodes": 999_000},
    })
}

/// The exact bytes the probe prints for `value`: compact JSON and a newline.
fn probe_bytes(value: &Value) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(value).unwrap();
    bytes.push(b'\n');
    bytes
}

/// The test's own SHA-256, independent of the support layer's.
fn sha256_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

s7_test! {
    fn capacity_probe_measurements_parse_strictly() {
        let good = probe_bytes(&probe_value("root", 1 << 40));
        let parsed = capacity::Measurement::parse(&good).unwrap();
        let platform = capacity::Platform { os: "testos".into(), architecture: "testarch".into(), filesystem: "0xabc".into(), binary_sha256: "b".repeat(64) };
        let volume = capacity::VolumeMeasurement { measured: capacity::Measured::Root, total_bytes: 1 << 42, available_bytes: 1 << 40, total_inodes: 1_000_000, available_inodes: 999_000 };
        assert_eq!(parsed, capacity::Measurement { platform, volume, sha256: sha256_of(&good) });
        assert_ne!(parsed.sha256, sha256_of(&good[..good.len() - 1]), "the digest covers the newline");
        let parent = capacity::Measurement::parse(&probe_bytes(&probe_value("parent", 0))).unwrap();
        assert_eq!((parent.volume.measured, parent.volume.available_bytes), (capacity::Measured::Parent, 0));

        let text = String::from_utf8(good.clone()).unwrap();
        let mut refused: Vec<(&str, Vec<u8>)> = vec![
            ("no newline", good[..good.len() - 1].to_vec()),
            ("CRLF", text.replace('\n', "\r\n").into_bytes()),
            ("two lines", good.repeat(2)),
            ("a blank line first", format!("\n{text}").into_bytes()),
            ("only a newline", b"\n".to_vec()),
            ("non-ASCII", text.replace("testos", "t\u{e9}stos").into_bytes()),
            ("a tab between tokens", text.replacen(',', ",\t", 1).into_bytes()),
            ("not JSON", b"{\"schema\": \n".to_vec()),
            ("an array", b"[]\n".to_vec()),
        ];
        type Edit = (&'static str, fn(&mut Value));
        let edits: Vec<Edit> = vec![
            ("an unknown top-level field", |v| v["extra"] = json!(1)),
            ("no volume", |v| { v.as_object_mut().unwrap().remove("volume"); }),
            ("another schema", |v| v["schema"] = json!("vlite.writer-image-measurement/2")),
            ("a platform that is not an object", |v| v["platform"] = json!("linux")),
            ("an unknown platform field", |v| v["platform"]["kernel"] = json!("6.6")),
            ("no filesystem", |v| { v["platform"].as_object_mut().unwrap().remove("filesystem"); }),
            ("an empty OS", |v| v["platform"]["os"] = json!("")),
            ("an OS with a space", |v| v["platform"]["os"] = json!("test os")),
            ("a numeric architecture", |v| v["platform"]["architecture"] = json!(64)),
            ("an uppercase digest", |v| v["platform"]["binary_sha256"] = json!("B".repeat(64))),
            ("a short digest", |v| v["platform"]["binary_sha256"] = json!("b".repeat(63))),
            ("an unknown volume field", |v| v["volume"]["free"] = json!(1)),
            ("no available inodes", |v| { v["volume"].as_object_mut().unwrap().remove("available_inodes"); }),
            ("measured both", |v| v["volume"]["measured"] = json!("both")),
            ("a negative count", |v| v["volume"]["total_bytes"] = json!(-1)),
            ("a fractional count", |v| v["volume"]["available_bytes"] = json!(1.5)),
            ("a string count", |v| v["volume"]["total_inodes"] = json!("1000000")),
            ("more bytes available than total", |v| v["volume"]["available_bytes"] = json!((1u64 << 42) + 1)),
            ("more inodes available than total", |v| v["volume"]["available_inodes"] = json!(1_000_001)),
            ("no bytes", |v| { v["volume"]["total_bytes"] = json!(0); v["volume"]["available_bytes"] = json!(0); }),
            ("no inodes", |v| { v["volume"]["total_inodes"] = json!(0); v["volume"]["available_inodes"] = json!(0); }),
        ];
        for (case, edit) in edits {
            let mut value = probe_value("root", 1 << 40);
            edit(&mut value);
            refused.push((case, probe_bytes(&value)));
        }
        for (case, bytes) in refused {
            let error = capacity::Measurement::parse(&bytes).expect_err(case);
            assert_eq!(error.kind(), Kind::Protocol, "{case}: {error}");
        }
    }
}

s7_test! {
    fn capacity_documents_hold_the_servers_rules_and_the_31b_bounds() {
        use capacity::{CapacityOptions, Envelope, KIB, MIB, Scenario};
        for (records, bound) in [(0, 0), (1, 64 * KIB + 16 * MIB), (16, MIB + 16 * MIB), (17, 17 * 64 * KIB + 2 * 16 * MIB), (4096, 256 * MIB + 256 * 16 * MIB)] {
            assert_eq!(capacity::journal_bound(records), Some(bound), "J for n={records}");
        }
        assert_eq!(capacity::journal_bound(u64::MAX), None);

        let measurement = capacity::Measurement::parse(&probe_bytes(&probe_value("parent", 1 << 40))).unwrap();
        let options = CapacityOptions::default();
        let envelope = options.envelope;
        let document = capacity::document(&measurement, &options).unwrap();
        let keys = |value: &Value| {
            let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };
        assert_eq!(keys(&document), ["budget_bytes", "free_reserve_bytes", "measurement_profile_id", "measurement_sha256", "overhead_bytes", "platform", "restore_envelope", "schema", "writer_profile"]);
        assert_eq!(document["schema"], "vlite.writer-image-capacity/1");
        assert_eq!(document["writer_profile"], "disposable-v1");
        assert_eq!(document["measurement_profile_id"], "s7-harness-fixture-v1");
        assert_eq!(document["measurement_sha256"], json!(measurement.sha256));
        assert_eq!(document["platform"], json!({"os": "testos", "architecture": "testarch", "filesystem": "0xabc", "binary_sha256": "b".repeat(64)}), "the probe's platform, value for value");
        let numbers = [&document["budget_bytes"], &document["overhead_bytes"], &document["free_reserve_bytes"]].map(Value::as_u64);
        assert_eq!(numbers, [Some(options.budget_bytes), Some(options.overhead_bytes), Some(options.free_reserve_bytes)]);
        assert_eq!(document["restore_envelope"], json!({
            "max_database_bytes": envelope.max_database_bytes,
            "max_bundle_bytes": envelope.max_bundle_bytes,
            "max_replay_segment_bytes": envelope.max_replay_segment_bytes,
            "max_restored_bytes": envelope.max_restored_bytes,
            "additional_peak_bytes": envelope.additional_peak_bytes,
            "additional_peak_inodes": envelope.additional_peak_inodes,
        }));
        let bytes = capacity::encode(&document).unwrap();
        assert!(bytes.len() <= 16 * 1024 && bytes.ends_with(b"}\n"), "{}", bytes.len());
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), document);
        let oversized = capacity::encode(&json!({"padding": "x".repeat(16 * 1024)})).unwrap_err();
        assert!(oversized.message().contains("above the server's 16384"), "{oversized}");

        let refuse = |options: &CapacityOptions, measurement: &capacity::Measurement, why: &str| {
            let error = capacity::document(measurement, options).expect_err(why);
            assert_eq!(error.kind(), Kind::Fixture, "{why}: {error}");
            assert!(error.message().contains(why), "{why}: {error}");
        };
        // Decision 31(b): C >= U0 + E + (S+1)L + H + J, with equality admitted,
        // and every term counted.
        let scenario = options.scenario;
        let least = capacity::least_budget(&options).unwrap();
        let sum = envelope.max_restored_bytes + envelope.additional_peak_bytes + (scenario.snapshots + 1) * scenario.largest_spool_bytes + options.overhead_bytes + capacity::journal_bound(scenario.journal_records).unwrap();
        assert_eq!(least, sum);
        assert!(least <= options.budget_bytes, "the defaults hold their own bound: {least}");
        let exact = CapacityOptions { budget_bytes: least, ..options };
        capacity::document(&measurement, &exact).unwrap();
        let bound = "decision 31(b)'s bound";
        refuse(&CapacityOptions { budget_bytes: least - 1, ..options }, &measurement, bound);
        refuse(&CapacityOptions { scenario: Scenario { snapshots: scenario.snapshots + 1, ..scenario }, ..exact }, &measurement, bound);
        refuse(&CapacityOptions { scenario: Scenario { largest_spool_bytes: scenario.largest_spool_bytes + 1, ..scenario }, ..exact }, &measurement, bound);
        refuse(&CapacityOptions { scenario: Scenario { journal_records: scenario.journal_records + 1, ..scenario }, ..exact }, &measurement, bound);
        refuse(&CapacityOptions { overhead_bytes: options.overhead_bytes + 1, ..exact }, &measurement, bound);
        refuse(&CapacityOptions { envelope: Envelope { max_restored_bytes: envelope.max_restored_bytes + 1, ..envelope }, ..exact }, &measurement, bound);
        refuse(&CapacityOptions { envelope: Envelope { additional_peak_bytes: envelope.additional_peak_bytes + 1, ..envelope }, ..exact }, &measurement, bound);
        // The measured volume holds C and the free reserve, with equality admitted.
        let mut tight = measurement.clone();
        tight.volume.available_bytes = options.budget_bytes + options.free_reserve_bytes;
        capacity::document(&tight, &options).unwrap();
        tight.volume.available_bytes -= 1;
        refuse(&options, &tight, "below the budget and free reserve");
        // The permit's peak covers a restore at the envelope's three maxima
        // (`RestorePlan::needed`), with equality admitted: the defaults sit on it.
        let need = 2 * (envelope.max_database_bytes + envelope.max_replay_segment_bytes) + envelope.max_bundle_bytes + 64 * MIB;
        assert_eq!(capacity::envelope_need(&envelope), Some(need));
        assert_eq!(envelope.additional_peak_bytes, need);
        let peak = "a restore at the envelope's maxima needs";
        refuse(&CapacityOptions { envelope: Envelope { max_database_bytes: envelope.max_database_bytes + 1, ..envelope }, ..options }, &measurement, peak);
        refuse(&CapacityOptions { envelope: Envelope { max_bundle_bytes: envelope.max_bundle_bytes + 1, ..envelope }, ..options }, &measurement, peak);
        refuse(&CapacityOptions { envelope: Envelope { max_replay_segment_bytes: envelope.max_replay_segment_bytes + 1, ..envelope }, ..options }, &measurement, peak);
        // The server's own rules, and the least overhead.
        refuse(&CapacityOptions { budget_bytes: 0, ..options }, &measurement, "the budget is zero");
        refuse(&CapacityOptions { envelope: Envelope { additional_peak_inodes: 0, ..envelope }, ..options }, &measurement, "reserves no inode");
        refuse(&CapacityOptions { envelope: Envelope { max_restored_bytes: envelope.max_database_bytes - 1, ..envelope }, ..options }, &measurement, "smaller than the largest database");
        capacity::document(&measurement, &CapacityOptions { overhead_bytes: 2 * MIB, ..options }).unwrap();
        refuse(&CapacityOptions { overhead_bytes: 2 * MIB - 1, ..options }, &measurement, "below 2097152");
        let mut upper = measurement.clone();
        upper.platform.binary_sha256 = "B".repeat(64);
        refuse(&options, &upper, "64 lowercase hex");
        let mut short = measurement.clone();
        short.sha256.pop();
        refuse(&options, &short, "64 lowercase hex");
        // Overflow is refused, never wrapped.
        refuse(&CapacityOptions { scenario: Scenario { snapshots: u64::MAX, ..scenario }, ..options }, &measurement, "bound overflows");
        refuse(&CapacityOptions { scenario: Scenario { journal_records: u64::MAX / 2, ..scenario }, ..options }, &measurement, "bound overflows");
        refuse(&CapacityOptions { free_reserve_bytes: u64::MAX, ..options }, &measurement, "the budget and free reserve overflow");
        refuse(&CapacityOptions { envelope: Envelope { max_database_bytes: u64::MAX, max_restored_bytes: u64::MAX, ..envelope }, ..options }, &measurement, "need overflows");
    }
}

s7_test! {
    fn capacity_probe_must_agree_with_the_harness_own_observations() {
        let program = WriterSpec::program();
        let bytes = std::fs::read(program).unwrap();
        assert!(bytes.len() > 64 * 1024, "the server binary spans many read chunks");
        assert_eq!(capacity::binary_sha256(program).unwrap(), sha256_of(&bytes));
        assert_eq!(capacity::filesystem_name(Path::new("/proc")).unwrap(), "0x9fa0", "procfs has no name of its own");
        assert_eq!(capacity::filesystem_name(Path::new("/dev/shm")).unwrap(), "tmpfs");
        let absent = std::env::temp_dir().join(format!("dd009-s7-absent-{}", ContainerPair::fresh().unwrap().id()));
        assert!(!absent.exists());
        assert_eq!(capacity::filesystem_name(&absent).unwrap_err().kind(), Kind::Fixture);
        let nul = Path::new(OsStr::from_bytes(b"/tmp/a\0b"));
        assert!(capacity::filesystem_name(nul).unwrap_err().message().contains("NUL"));
        assert_eq!(capacity::binary_sha256(&absent).unwrap_err().kind(), Kind::Fixture);
        // The probe must agree with them, value for value, and have measured
        // the directory it should have.
        let measurement = capacity::Measurement::parse(&probe_bytes(&probe_value("parent", 1))).unwrap();
        let platform = measurement.platform.clone();
        capacity::check_probe(&measurement, capacity::Measured::Parent, &platform).unwrap();
        let wrong = capacity::check_probe(&measurement, capacity::Measured::Root, &platform).unwrap_err();
        assert!(wrong.message().contains("measured the Parent, not the Root"), "{wrong}");
        type Drift = (&'static str, fn(&mut capacity::Platform));
        let drifts: [Drift; 4] = [
            ("os", |p| p.os = "linux".into()),
            ("architecture", |p| p.architecture = "x86_64".into()),
            ("filesystem", |p| p.filesystem = "ext4".into()),
            ("binary_sha256", |p| p.binary_sha256 = "c".repeat(64)),
        ];
        for (field, drift) in drifts {
            let mut observed = platform.clone();
            drift(&mut observed);
            let error = capacity::check_probe(&measurement, capacity::Measured::Parent, &observed).unwrap_err();
            assert_eq!(error.kind(), Kind::Fixture, "{field}: {error}");
            assert!(error.message().contains("is not the harness's own observation"), "{field}: {error}");
        }
    }
}

s7_test! {
    fn operator_stdout_bytes_are_kept_exactly_as_printed() {
        run_case("tool-bytes", |fixture| {
            // A CR before the newline, a byte that is not UTF-8, a tab, and no
            // final newline: printf's escapes, so the argument itself is ASCII.
            let spec = WriterSpec::self_test_tool("/usr/bin/printf", [r#"{"a":1}\r\n\377\tz"#]);
            let tool = fixture.spawn_writer("bytes", spec)?;
            let (status, bytes) = tool.wait_tool_bytes(soon(30))?;
            assert!(status.success(), "{status:?}");
            assert_eq!(bytes, b"{\"a\":1}\r\n\xff\tz");
            // The frames' text is sanitized: the CR dropped, the byte replaced,
            // and a newline added after the unterminated line.
            let (_, text) = tool.wait_tool(soon(30))?;
            assert_eq!(text, "{\"a\":1}\n\u{fffd}\tz\n");
            let plain = fixture.spawn_writer("plain", WriterSpec::self_test_program("/usr/bin/printf", ["x"]))?;
            let error = plain.wait_tool_bytes(soon(30)).unwrap_err();
            assert!(error.message().contains("was not spawned as an operator command"), "{error}");
            Ok(())
        });
    }
}

s7_test! {
    /// The capacity file from the real probe (C2a) of the exact binary the writers launch. The
    /// probe measures the absent root's parent and creates nothing. The file is owner-only,
    /// beside the authority's files, exactly its document, and its platform is the harness's own
    /// observation. A label whose file exists is refused before the probe runs. A budget below
    /// decision 31(b)'s bound, and a file inside the image root, are refused and write nothing.
    /// Once the root exists, the probe measures the root itself.
    fn capacity_file_is_generated_from_the_probe_of_the_exact_binary() {
        run_case("capacity-file", |fixture| {
            let files = fixture.authority_files("cap")?;
            let parent = files.image_root.parent().unwrap().to_path_buf();
            assert!(!files.image_root.exists(), "the writer creates its image root itself");
            let before = image_root::tree(&parent)?;
            let options = capacity::CapacityOptions::default();
            let file = fixture.capacity_file("cap", &files, &options)?;
            // The probe measured the root's parent and wrote nothing.
            assert!(!files.image_root.exists(), "the probe never creates the root");
            assert_eq!(image_root::tree(&parent)?, before);
            assert_eq!(file.measurement.volume.measured, capacity::Measured::Parent);
            // The file is owner-only, beside the authority's files, outside the image root, and
            // exactly its document, with its digest.
            assert_eq!(file.path, files.dir.join("capacity-cap.json"));
            assert!(!file.path.starts_with(&files.image_root));
            assert_eq!(std::fs::symlink_metadata(&file.path).unwrap().permissions().mode() & 0o777, 0o600);
            let bytes = std::fs::read(&file.path).unwrap();
            assert_eq!(sha256_of(&bytes), file.sha256);
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), file.document);
            assert_eq!(file.document, capacity::document(&file.measurement, &options)?);
            // Its platform is the running binary's, by the test's own observation: coreutils
            // hashes the binary, independently of the harness and of the probe.
            let hashed = std::process::Command::new("/usr/bin/sha256sum").arg(WriterSpec::program()).output().unwrap();
            assert!(hashed.status.success(), "{hashed:?}");
            let binary = String::from_utf8(hashed.stdout).unwrap().split_whitespace().next().unwrap().to_owned();
            assert_eq!(file.document["platform"], json!({
                "os": std::env::consts::OS,
                "architecture": std::env::consts::ARCH,
                "filesystem": capacity::filesystem_name(&parent)?,
                "binary_sha256": binary,
            }));
            // A file is created new: the same label again is refused before the probe runs.
            let again = fixture.capacity_file("cap", &files, &options).unwrap_err();
            assert_eq!(again.kind(), Kind::Fixture, "{again}");
            assert!(again.message().contains("capacity-cap.json already exists"), "{again}");
            assert_eq!(std::fs::read(&file.path).unwrap(), bytes);
            // A budget below decision 31(b)'s bound fails loudly and writes nothing.
            let least = capacity::least_budget(&options).unwrap();
            let short = capacity::CapacityOptions { budget_bytes: least - 1, ..options };
            let refused = fixture.capacity_file("short", &files, &short).unwrap_err();
            assert!(refused.message().contains("decision 31(b)'s bound"), "{refused}");
            assert!(!files.dir.join("capacity-short.json").exists());
            // A capacity file inside the image root is refused before the probe runs, and is
            // written nowhere.
            let inside = fixture::AuthorityFiles { image_root: files.dir.clone(), ..files.clone() };
            let refused = fixture.capacity_file("inside", &inside, &options).unwrap_err();
            assert!(refused.message().contains("inside the image root"), "{refused}");
            assert!(!fixture.root().join("logs/probe-inside.stdout.log").exists(), "no probe ran");
            assert!(!files.dir.join("capacity-inside.json").exists());
            // Once the root exists, the probe measures the root itself.
            std::fs::create_dir(&files.image_root).unwrap();
            std::fs::set_permissions(&files.image_root, std::fs::Permissions::from_mode(0o700)).unwrap();
            let rooted = fixture.capacity_file("root", &files, &options)?;
            assert_eq!(rooted.measurement.volume.measured, capacity::Measured::Root);
            assert_eq!(rooted.measurement.platform, file.measurement.platform);
            Ok(())
        });
    }
}

s7_test! {
    /// C2d makes `--writer-image-capacity-file` mandatory for every disposable-v1 start, so the
    /// fixture supplies it. A start with no file of its own gets its image root's generated
    /// file, `authority-<label>/capacity-<name>.json`, from one probe of that root
    /// (`probe-<label>-<name>`) at the root's first start. A later start on the same root reuses
    /// it, another root gets its own, and a start given its own file keeps exactly that one. The
    /// child's argv carries the file once, after its other arguments. The server accepts it: each
    /// start passes the capacity checks and opens the volume's ledger, then refuses
    /// `writer_image_base_missing` at an authority with no base. A root outside the fixture's
    /// authority layout is refused before anything is probed, written or spawned.
    fn disposable_starts_take_their_roots_generated_capacity_file() {
        run_case("capacity-flip", |fixture| {
            let files = fixture.authority_files("flip")?;
            fixture.init_authority("authority-init", &files, WriterProfile::DisposableV1)?;
            let spec = files.disposable();
            assert_eq!(spec.needs_capacity(), Some(files.image_root.as_path()));
            assert!(!spec.args().iter().any(|arg| arg == "--writer-image-capacity-file"), "{:?}", spec.args());
            assert_eq!(spec.capacity_file(&files.dir.join("capacity-own.json")).needs_capacity(), None, "its own file");
            assert_eq!(WriterSpec::legacy_local(&files.dir.join("legacy.vlite")).needs_capacity(), None);
            assert_eq!(WriterSpec::tool(["authority"]).needs_capacity(), None);
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: 2 };
            // Each start waits at its go gate, so its argv can be read; once released, it refuses
            // at the missing base, which the server reads only after the capacity checks.
            let start = |fixture: &mut Fixture, label: &str, spec: WriterSpec| -> HarnessResult<Vec<OsString>> {
                let capability = fixture.capability(label)?;
                let mut writer = fixture.spawn_writer(label, spec.control(&capability))?;
                let mut control = writer.wait_control(soon(30))?;
                let argv = argv_of(writer.pid());
                let refused = match control.go() {
                    Ok(()) => control.wait_attempt(&expected, soon(30)).expect_err("no attempt without a base"),
                    Err(error) => error,
                };
                assert_eq!(refusals::reported(&refused), WRITER_IMAGE_BASE_MISSING.expected(), "{label}: {refused}");
                let status = writer.exit_status()?.expect("the refusing start was reaped");
                assert_eq!(status.code(), Some(1), "{label}: {status:?}");
                assert_eq!(argv[0], WriterSpec::program().as_os_str(), "{label}");
                Ok(argv[1..].to_vec())
            };
            let probes = |fixture: &Fixture| -> Vec<String> {
                entry_names(&fixture.root().join("logs"))
                    .iter()
                    .filter_map(|name| name.strip_prefix("probe-")?.strip_suffix(".stdout.log").map(str::to_owned))
                    .collect()
            };
            let with_file = |files: &fixture::AuthorityFiles, path: &Path| files.disposable().capacity_file(path).args().to_vec();
            // The root's first start: one probe of the absent root, then the file, once, last.
            let generated = files.dir.join("capacity-a.json");
            assert_eq!(start(fixture, "first", files.disposable())?, with_file(&files, &generated));
            assert_eq!(probes(fixture), ["flip-a"]);
            let file = fixture.generated_capacity(&files.image_root)?;
            assert_eq!(file.path, generated);
            assert_eq!(file.measurement.volume.measured, capacity::Measured::Parent);
            assert_eq!(std::fs::symlink_metadata(&generated).unwrap().permissions().mode() & 0o777, 0o600);
            let bytes = std::fs::read(&generated).unwrap();
            assert_eq!(sha256_of(&bytes), file.sha256);
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), file.document);
            assert_eq!(file.document, capacity::document(&file.measurement, &capacity::CapacityOptions::default())?);
            assert_eq!(entry_names(&files.image_root), ["capacity-v1"], "the capacity ledger (C1) and no attempt");
            // A later start on the same root reuses the file: no second probe, the same bytes.
            assert_eq!(start(fixture, "second", files.disposable())?, with_file(&files, &generated));
            assert_eq!(probes(fixture), ["flip-a"], "one probe per root");
            assert_eq!(std::fs::read(&generated).unwrap(), bytes);
            // Another root of the same authority gets its own file from its own probe.
            std::fs::create_dir(files.dir.join("b")).unwrap();
            std::fs::set_permissions(files.dir.join("b"), std::fs::Permissions::from_mode(0o700)).unwrap();
            let other = fixture::AuthorityFiles { image_root: files.dir.join("b").join("writer-images"), ..files.clone() };
            let generated_b = files.dir.join("capacity-b.json");
            assert_eq!(start(fixture, "other-root", other.disposable())?, with_file(&other, &generated_b));
            assert_eq!(probes(fixture), ["flip-a", "flip-b"]);
            assert_eq!(fixture.generated_capacity(&other.image_root)?.path, generated_b);
            // A start given its own file keeps exactly that one, and nothing is generated for it.
            let own = fixture.capacity_file("own", &files, &capacity::CapacityOptions::default())?;
            assert_eq!(start(fixture, "own-file", own.apply(files.disposable()))?, with_file(&files, &own.path));
            assert_eq!(probes(fixture), ["flip-a", "flip-b", "own"]);
            assert_eq!(std::fs::read(&generated).unwrap(), bytes);
            // A root outside the layout is refused before anything is probed, written or spawned.
            let foreign = fixture::AuthorityFiles { image_root: files.dir.join("writer-images"), ..files.clone() };
            let refused = fixture.spawn_writer("foreign", foreign.disposable()).unwrap_err();
            assert_eq!(refused.kind(), Kind::Fixture, "{refused}");
            assert!(refused.message().contains("is not authority-<label>/<name>/writer-images"), "{refused}");
            assert!(!fixture.root().join("logs/foreign.stdout.log").exists(), "nothing spawned");
            let outside = std::env::temp_dir().join(format!("authority-flip-{}", fixture.containers().id()));
            for root in [
                outside.join("a").join("writer-images"),
                files.dir.join("c").join("images"),
                files.dir.join("abcdefghi").join("writer-images"),
                fixture.root().join("flip").join("a").join("writer-images"),
                fixture.root().join("authority-FLIP").join("a").join("writer-images"),
            ] {
                let refused = fixture.generated_capacity(&root).unwrap_err();
                assert_eq!(refused.kind(), Kind::Fixture, "{}: {refused}", root.display());
                assert!(refused.message().contains("in this fixture's root, so it has no generated capacity file"), "{}: {refused}", root.display());
            }
            assert_eq!(probes(fixture), ["flip-a", "flip-b", "own"], "nothing probed");
            assert_eq!(entry_names(&files.dir), ["a", "b", "capacity-a.json", "capacity-b.json", "capacity-own.json", "policy.json", "target.json"]);
            Ok(())
        });
    }
}

// The rows' bootstrap and observations: a seed publication taken to R(E)
// through the binary's own verbs, and the server's structured log events.

s7_test! {
    fn bootstrap_checks_refuse_any_single_field_mismatch() {
        let sha = |digit: char| digit.to_string().repeat(64);
        let h1 = json!({"epoch": 1, "set_id": "20261203T000000Z-0123456789abcdef", "manifest_sha256": sha('a'), "index_sha256": null, "sequence": 7, "chain_sha256": sha('c')});
        let printed = json!({"schema": bootstrap::SEED_RECEIPT_SCHEMA, "seed_receipt_digest": sha('d'), "writer_id": "1".repeat(32), "epoch": 1, "head": h1});
        let summary = |epoch: u64, revision: char, phase: &str, writer: bool, base: &Value, head: &Value, etag: &str| {
            json!({
                "schema": bootstrap::RECORD_SCHEMA, "installation_id": "s7-install", "scope_id": "s7-scope",
                "lineage": "0123456789abcdef", "epoch": epoch, "revision": revision.to_string().repeat(32),
                "phase": phase, "writer_present": writer, "base": base, "head": head,
                "writer_profile": "disposable-v1", "etag": etag,
            })
        };
        let seeded_json = summary(1, 'e', "serving", true, &Value::Null, &h1, "\"0x1\"");
        let recovering_json = summary(2, 'f', "recovering", false, &h1, &Value::Null, "\"0x2\"");
        let record = json!({
            "schema": bootstrap::RECORD_SCHEMA, "installation_id": "s7-install", "scope_id": "s7-scope",
            "lineage": "0123456789abcdef", "writer_id": null, "epoch": 2, "revision": "f".repeat(32),
            "phase": "recovering", "base": h1, "head": null, "claimed_unix_ms": null, "writer_profile": "disposable-v1",
        });
        let transfer_json = json!({"cas": {"record": record, "etag": "\"0x2\""}, "readback": {"record": record, "etag": "\"0x2\""}});
        // Valid output parses, and the checks pass.
        let receipt = bootstrap::staged_receipt(&printed, format!("{printed}\n").as_bytes()).expect("the staged receipt");
        let seeded = AuthorityView::parse(&seeded_json).expect("the seeded summary");
        let transfer = Transfer::parse(&transfer_json).expect("the transfer");
        let recovering = AuthorityView::parse(&recovering_json).expect("the recovering summary");
        assert_eq!((seeded.epoch, seeded.phase, seeded.etag.as_deref()), (1, Phase::Serving, Some("\"0x1\"")));
        assert_eq!((transfer.cas.writer_id.as_deref(), transfer.cas.claimed_unix_ms), (None, None));
        assert_eq!(transfer.cas.view, recovering);
        assert_eq!(bootstrap::check_seeded("s7-install", "s7-scope", &receipt, &seeded), Ok(()));
        assert_eq!(bootstrap::check_transferred(&seeded, &transfer, &recovering), Ok(()));
        // Optional: a summary without an ETag or a profile, and a head with an index.
        let mut plain = seeded_json.clone();
        plain.as_object_mut().unwrap().retain(|key, _| key != "etag" && key != "writer_profile");
        plain["head"]["index_sha256"] = json!(sha('b'));
        let plain = AuthorityView::parse(&plain).expect("a summary without an ETag or a profile");
        assert_eq!((plain.etag, plain.writer_profile), (None, None));
        assert_eq!(plain.head.and_then(|head| head.index_sha256), Some(sha('b')));
        // The staged receipt must be the printed one.
        let mut other = printed.clone();
        other["seed_receipt_digest"] = json!(sha('e'));
        for staged in [other.to_string().into_bytes(), b"{".to_vec(), Vec::new()] {
            assert!(bootstrap::staged_receipt(&printed, &staged).is_err(), "{}", String::from_utf8_lossy(&staged));
        }
        // Each parser requires every field and refuses any other; `show` never names the writer.
        type Parses = fn(&Value) -> bool;
        let parsers: [(&str, &Value, Parses, &[&str]); 4] = [
            ("head", &h1, |value| bootstrap::Head::parse(value).is_ok(), &[]),
            ("receipt", &printed, |value| SeedReceipt::parse(value).is_ok(), &[]),
            ("summary", &seeded_json, |value| AuthorityView::parse(value).is_ok(), &["writer_profile", "etag"]),
            ("transfer", &transfer_json, |value| Transfer::parse(value).is_ok(), &[]),
        ];
        for (what, valid, parses, optional) in parsers {
            assert!(parses(valid), "{what}");
            let mut extra = valid.clone();
            extra["writer_id_prefix"] = json!("11111111");
            assert!(!parses(&extra), "{what} with an unexpected field");
            for key in valid.as_object().unwrap().keys().filter(|key| !optional.contains(&key.as_str())) {
                let mut missing = valid.clone();
                missing.as_object_mut().unwrap().remove(key);
                assert!(!parses(&missing), "{what} without {key}");
            }
        }
        let mut leak = seeded_json.clone();
        leak["writer_id"] = json!("1".repeat(32));
        assert!(AuthorityView::parse(&leak).is_err(), "a summary naming the writer");
        for side in ["cas", "readback"] {
            for key in record.as_object().unwrap().keys().filter(|key| *key != "writer_profile") {
                let mut missing = transfer_json.clone();
                missing[side]["record"].as_object_mut().unwrap().remove(key);
                assert!(Transfer::parse(&missing).is_err(), "the {side} record without {key}");
            }
            let mut extra = transfer_json.clone();
            extra[side]["record"]["writer_present"] = json!(false);
            assert!(Transfer::parse(&extra).is_err(), "the {side} record with an unexpected field");
        }
        // ... and each invalid value.
        let documents: [(&str, &Value, Parses); 3] = [
            ("summary", &seeded_json, |value| AuthorityView::parse(value).is_ok()),
            ("receipt", &printed, |value| SeedReceipt::parse(value).is_ok()),
            ("transfer", &transfer_json, |value| Transfer::parse(value).is_ok()),
        ];
        for (which, pointer, value) in [
            ("summary", "/schema", json!("vlite.writer-authority/2")),
            ("summary", "/installation_id", json!("")),
            ("summary", "/installation_id", json!("s7 install")),
            ("summary", "/scope_id", json!("s".repeat(129))),
            ("summary", "/lineage", json!("0123456789ABCDEF")),
            ("summary", "/lineage", json!("0123456789abcde")),
            ("summary", "/epoch", json!(0)),
            ("summary", "/epoch", json!(-1)),
            ("summary", "/epoch", json!("1")),
            ("summary", "/revision", json!("e".repeat(31))),
            ("summary", "/phase", json!("claimed")),
            ("summary", "/phase", json!("Serving")),
            ("summary", "/writer_present", json!(1)),
            ("summary", "/writer_profile", Value::Null),
            ("summary", "/writer_profile", json!("legacy")),
            ("summary", "/etag", json!("")),
            ("summary", "/etag", json!("\"0x1\" 2")),
            ("summary", "/etag", json!(1)),
            ("summary", "/head/epoch", json!(0)),
            ("summary", "/head/set_id", json!("")),
            ("summary", "/head/set_id", json!("s7-h1")),
            ("summary", "/head/set_id", json!("20261203T000000Z-0123456789ABCDEF")),
            ("summary", "/head/set_id", json!("20261203T000000Z-0123456789abcde")),
            ("summary", "/head/manifest_sha256", json!(sha('A'))),
            ("summary", "/head/index_sha256", json!("ab")),
            ("summary", "/head/sequence", json!(-7)),
            ("summary", "/head/chain_sha256", Value::Null),
            ("receipt", "/schema", json!("vlite.tenant-seed-receipt/1")),
            ("receipt", "/seed_receipt_digest", json!(sha('g'))),
            ("receipt", "/writer_id", json!("1".repeat(31))),
            ("receipt", "/epoch", json!(0)),
            ("receipt", "/head", Value::Null),
            ("transfer", "/cas/etag", Value::Null),
            ("transfer", "/readback/etag", json!("")),
            ("transfer", "/cas/record/writer_id", json!("x".repeat(32))),
            ("transfer", "/readback/record/claimed_unix_ms", json!(-1)),
            ("transfer", "/cas/record/writer_profile", Value::Null),
            ("transfer", "/readback/record/phase", json!("Recovering")),
        ] {
            let (_, valid, parses) = documents.iter().find(|(name, _, _)| *name == which).unwrap();
            let mut document = (*valid).clone();
            *document.pointer_mut(pointer).unwrap() = value.clone();
            assert!(!parses(&document), "{which} {pointer} = {value}");
        }
        // check_seeded refuses each single-field mismatch.
        type SeededCase = (&'static str, fn(&mut SeedReceipt, &mut AuthorityView));
        let seeded_cases: [SeededCase; 12] = [
            ("another installation", |_, view| view.installation_id = "s7-other".into()),
            ("another scope", |_, view| view.scope_id = "s7-other".into()),
            ("an unmarked record", |_, view| view.writer_profile = None),
            ("a record at another epoch", |_, view| view.epoch = 2),
            ("a receipt at another epoch", |receipt, view| {
                receipt.epoch = 2;
                receipt.head.epoch = 2;
                view.head = Some(receipt.head.clone());
            }),
            ("a receipt and a record at E=2", |receipt, view| {
                receipt.epoch = 2;
                receipt.head.epoch = 2;
                view.epoch = 2;
                view.head = Some(receipt.head.clone());
            }),
            ("a receipt head of another epoch", |receipt, view| {
                receipt.head.epoch = 2;
                view.head = Some(receipt.head.clone());
            }),
            ("a recovering record", |_, view| view.phase = Phase::Recovering),
            ("no writer", |_, view| view.writer_present = false),
            ("a base", |receipt, view| view.base = Some(receipt.head.clone())),
            ("no head", |_, view| view.head = None),
            ("another head", |_, view| view.head.as_mut().unwrap().sequence += 1),
        ];
        for (why, mutate) in seeded_cases {
            let (mut receipt, mut view) = (receipt.clone(), seeded.clone());
            mutate(&mut receipt, &mut view);
            assert!(bootstrap::check_seeded("s7-install", "s7-scope", &receipt, &view).is_err(), "{why}");
        }
        // check_transferred refuses each single-field mismatch. A change to the transferred
        // record applies to the CAS, its readback and `show` alike, so it breaks one check.
        type Change = fn(&mut AuthorityView);
        let alike: [(&str, Change); 12] = [
            ("another installation", |view| view.installation_id = "s7-other".into()),
            ("another lineage", |view| view.lineage = "fedcba9876543210".into()),
            ("an unmarked record", |view| view.writer_profile = None),
            ("a skipped epoch", |view| view.epoch = 3),
            ("a serving record", |view| view.phase = Phase::Serving),
            ("a present writer", |view| view.writer_present = true),
            ("a kept head", |view| view.head = view.base.clone()),
            ("no base", |view| view.base = None),
            ("another base", |view| view.base.as_mut().unwrap().sequence += 1),
            ("the seeded revision", |view| view.revision = "e".repeat(32)),
            ("the seeded ETag", |view| view.etag = Some("\"0x1\"".into())),
            ("no ETag", |view| view.etag = None),
        ];
        for (why, change) in alike {
            let (mut transfer, mut recovering) = (transfer.clone(), recovering.clone());
            change(&mut transfer.cas.view);
            change(&mut transfer.readback.view);
            change(&mut recovering);
            assert!(bootstrap::check_transferred(&seeded, &transfer, &recovering).is_err(), "{why}");
        }
        type TransferCase = (&'static str, fn(&mut Transfer, &mut AuthorityView));
        let transfer_cases: [TransferCase; 5] = [
            ("a readback that differs", |transfer, _| transfer.readback.view.etag = Some("\"0x3\"".into())),
            ("a writer ID", |transfer, _| {
                transfer.cas.writer_id = Some("2".repeat(32));
                transfer.readback.writer_id = Some("2".repeat(32));
            }),
            ("a claim time", |transfer, _| {
                transfer.cas.claimed_unix_ms = Some(1);
                transfer.readback.claimed_unix_ms = Some(1);
            }),
            ("show without the ETag", |_, recovering| recovering.etag = None),
            ("show of another revision", |_, recovering| recovering.revision = "0".repeat(32)),
        ];
        for (why, mutate) in transfer_cases {
            let (mut transfer, mut recovering) = (transfer.clone(), recovering.clone());
            mutate(&mut transfer, &mut recovering);
            assert!(bootstrap::check_transferred(&seeded, &transfer, &recovering).is_err(), "{why}");
        }
        // A record with no head freezes its base; one with both freezes its head; one with
        // neither freezes nothing.
        let mut headless = seeded.clone();
        headless.base = headless.head.take();
        assert_eq!(bootstrap::check_transferred(&headless, &transfer, &recovering), Ok(()));
        let mut both = seeded.clone();
        both.base = both.head.clone().map(|head| bootstrap::Head { sequence: head.sequence - 1, ..head });
        assert_eq!(bootstrap::check_transferred(&both, &transfer, &recovering), Ok(()));
        let (mut stale, mut shown) = (transfer.clone(), recovering.clone());
        stale.cas.view.base = both.base.clone();
        stale.readback.view.base = both.base.clone();
        shown.base = both.base.clone();
        assert!(bootstrap::check_transferred(&both, &stale, &shown).is_err(), "the base frozen in place of the head");
        headless.base = None;
        let (mut baseless, mut shown) = (transfer.clone(), recovering.clone());
        baseless.cas.view.base = None;
        baseless.readback.view.base = None;
        shown.base = None;
        assert!(bootstrap::check_transferred(&headless, &baseless, &shown).is_err(), "nothing to freeze");
    }
}

s7_test! {
    fn seed_publication_prints_its_staged_receipt_and_show_reads_it_back() {
        run_case("seed-publish", |fixture| {
            let files = fixture.authority_files("seed")?;
            let seed = fixture.seed_publish("seed-publish", &files)?;
            assert!(seed.seed_id.len() == 32 && seed.seed_id.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()), "{}", seed.seed_id);
            assert_eq!(std::fs::metadata(&seed.staging).unwrap().permissions().mode() & 0o777, 0o700, "a private staging directory");
            let mut staged: Vec<String> = std::fs::read_dir(&seed.staging).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).collect();
            staged.sort();
            let id = &seed.seed_id;
            assert_eq!(staged, [format!("{id}.seed-publish-receipt.json"), format!("{id}.seed-receipt.json"), format!("{id}.vlite")]);
            let seeded = fixture.show("seed-show", &files)?;
            assert_eq!(bootstrap::check_seeded(&files.installation_id, &files.scope_id, &seed.receipt, &seeded), Ok(()));
            // The lineage is the publication's output: `authority init` never ran.
            assert_ne!(seeded.lineage, files.lineage);
            Ok(())
        });
    }
}

s7_test! {
    fn log_events_are_kept_in_order_bounded_and_complete_only_after_exit() {
        let frame = |seq: u64, stream: Stream, text: &str, truncated: bool| Frame { stream, seq, text: text.into(), truncated, terminated: true };
        const EVENT: &str = "writer_archive_baseline_confirmed";
        let line = r#"{"epoch":2,"event":"writer_archive_baseline_confirmed"}"#;
        // A log event is a whole stderr line that is a JSON object with that `event`.
        assert!(frames::is_log_event(&frame(1, Stream::Stderr, line, false), EVENT));
        assert_eq!(frames::log_event(&frame(1, Stream::Stderr, line, false)), Some(json!({"epoch": 2, "event": EVENT})));
        for (stream, text, truncated, why) in [
            (Stream::Stdout, line, false, "on stdout"),
            (Stream::Stderr, line, true, "a truncated line"),
            (Stream::Stderr, r#"{"event":"writer_first_head_published"}"#, false, "another event"),
            (Stream::Stderr, EVENT, false, "not JSON"),
            (Stream::Stderr, r#"[{"event":"writer_archive_baseline_confirmed"}]"#, false, "not an object"),
            (Stream::Stderr, r#"{"event":"writer_archive_baseline_confirmed","schema":"vlite.ha-control/1"}"#, false, "a journal frame"),
        ] {
            assert!(!frames::is_log_event(&frame(1, stream, text, truncated), EVENT), "{why}");
        }
        assert_eq!(frames::log_event(&frame(1, Stream::Stderr, line, true)), None);
        assert_eq!(frames::log_event(&frame(1, Stream::Stderr, "[1]", false)), None);
        // A capture keeps them in stderr order, apart from the journal and the refusal line.
        let journal = format!(r#"{{"command":null,"detail":null,"event":"{EVENT}","id":null,"pid":4242,"run":"s7-events-1","schema":"vlite.ha-control/1","site":null}}"#);
        let capture = Capture::new(Some(RunId::new("s7-events-1").unwrap()), 4242, None);
        capture.observe(&frame(1, Stream::Stderr, r#"{"epoch":2,"event":"writer_authority_claimed"}"#, false));
        capture.observe(&frame(2, Stream::Stderr, &journal, false));
        capture.observe(&frame(3, Stream::Stderr, "plain text", false));
        capture.observe(&frame(4, Stream::Stderr, r#"{"event":5}"#, false));
        capture.observe(&frame(5, Stream::Stderr, line, false));
        capture.observe(&frame(6, Stream::Stderr, r#"{"code":"writer_fenced","error":"writer_fenced: fenced","status":409}"#, false));
        let (events, missed) = capture.log_events();
        let names: Vec<(u64, &str)> = events.iter().map(|event| (event.seq, event.event.as_str())).collect();
        assert_eq!((names, missed), (vec![(1, "writer_authority_claimed"), (5, EVENT)], 0));
        assert_eq!(events[1].fields, json!({"epoch": 2, "event": EVENT}));
        assert_eq!(capture.events().len(), 1, "the journal frame went to the journal");
        assert_eq!(capture.refusal().map(|refusal| refusal.error), Some("writer_fenced: fenced".into()));
        assert!(capture.violations().is_empty(), "{:?}", capture.violations());
        // A wait finds the first match from its cursor on that satisfies its predicate.
        let seq = |result: Result<LogEvent, LogMiss>| result.map(|event| event.seq);
        assert_eq!(seq(capture.wait_log_event(0, EVENT, Instant::now(), |fields| fields["epoch"] == 2)), Ok(5));
        assert_eq!(seq(capture.wait_log_event(2, EVENT, Instant::now(), |_| true)), Err(LogMiss::Deadline));
        assert_eq!(seq(capture.wait_log_event(0, EVENT, Instant::now(), |fields| fields["epoch"] == 3)), Err(LogMiss::Deadline));
        // A line that could have been an event but cannot be read is missed, and so is an event
        // beyond the bound: a wait can then no longer rule an event out, and fails at once.
        capture.observe(&frame(7, Stream::Stderr, r#"{"event":"writer_fenced""#, true));
        capture.observe(&frame(8, Stream::Stderr, r#"{"event":"writer_fenced""#, false));
        assert_eq!(capture.log_events().1, 2);
        assert!(capture.violations().is_empty(), "{:?}", capture.violations());
        let started = Instant::now();
        assert_eq!(seq(capture.wait_log_event(0, "writer_fenced", soon(30), |_| true)), Err(LogMiss::Incomplete));
        assert_eq!(seq(capture.wait_log_event(0, EVENT, soon(30), |_| true)), Ok(5), "a kept event is still found");
        let bounded = Capture::new(None, 4242, None);
        for seq in 1..=(capture::MAX_LOG_EVENTS as u64 + 1) {
            bounded.observe(&frame(seq, Stream::Stderr, r#"{"event":"tick"}"#, false));
        }
        assert_eq!((bounded.log_events().0.len(), bounded.log_events().1), (capture::MAX_LOG_EVENTS, 1));
        assert_eq!(seq(bounded.wait_log_event(0, "tock", soon(30), |_| true)), Err(LogMiss::Incomplete));
        // A closed capture answers at once.
        let closed = Capture::new(None, 4242, None);
        closed.close();
        assert_eq!(seq(closed.wait_log_event(0, EVENT, soon(30), |_| true)), Err(LogMiss::Closed));
        assert!(started.elapsed() < Duration::from_secs(5), "no miss waits out its deadline");
        // A real child: its complete list exists only once it has exited and its drains
        // finished, and never once its log missed an event. It waits on a FIFO gate, then logs
        // an event and a line over the frame bound that starts as an object.
        let gates = scratch("event-gates");
        let gate = gates.join("gate");
        let gate_path = CString::new(gate.as_os_str().as_bytes()).unwrap();
        // SAFETY: a valid NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(gate_path.as_ptr(), 0o600) }, 0);
        let script = r#"printf '{"event":"tick","n":1}\n' >&2; read line < "$0"; printf '{"event":"tick","n":2}\n' >&2; printf '{"event":"long","pad":"' >&2; i=0; while [ $i -lt 1700 ]; do printf 'xxxxxxxxxx' >&2; i=$((i+1)); done; printf '"}\n' >&2"#;
        let mut fixture = Fixture::with_options("events", no_artifacts()).unwrap();
        let child = fixture.spawn_writer("events", WriterSpec::self_test_program("/bin/sh", [OsStr::new("-c"), OsStr::new(script), gate.as_os_str()])).unwrap();
        assert_eq!(child.wait_event(soon(10), "tick", |_| true).unwrap().fields, json!({"event": "tick", "n": 1}));
        let cursor = child.event_cursor();
        assert_eq!(cursor, 1);
        let running = child.events_after_exit().unwrap_err();
        assert!(running.message().contains("it still runs"), "{running}");
        // Read and write, so opening never blocks and the line waits for the child.
        let mut opened = std::fs::OpenOptions::new().read(true).write(true).open(&gate).unwrap();
        opened.write_all(b"go\n").unwrap();
        assert_eq!(child.wait_event_from(cursor, soon(10), "tick", |_| true).unwrap().fields, json!({"event": "tick", "n": 2}));
        assert!(child.wait_exit(soon(10)).unwrap().success());
        drop(opened);
        let incomplete = child.events_after_exit().unwrap_err();
        assert!(incomplete.message().contains("1 events were missed"), "{incomplete}");
        fixture.finish().unwrap();
        std::fs::remove_dir_all(&gates).unwrap();
    }
}

s7_test! {
    /// The image-root snapshot a row compares to prove that a refused start allocated nothing:
    /// every directory and file name, each JSON witness's exact bytes, any other file by name
    /// only. A link, a special file, a witness over 1 MiB or over 4096 entries fail it, so it
    /// never returns a partial view.
    fn image_root_tree_keeps_every_name_and_witness_byte_and_refuses_links() {
        use image_root::Entry;
        let root = scratch("image-tree");
        let attempt = root.join("lineage").join("2").join("attempt");
        std::fs::create_dir_all(&attempt).unwrap();
        std::fs::write(attempt.join("intent.json"), b"{\"stage\":\"intent\"}").unwrap();
        std::fs::write(attempt.join("db.vlite"), b"database bytes").unwrap();
        let expected: image_root::Tree = [
            ("lineage", Entry::Directory),
            ("lineage/2", Entry::Directory),
            ("lineage/2/attempt", Entry::Directory),
            ("lineage/2/attempt/db.vlite", Entry::File),
            ("lineage/2/attempt/intent.json", Entry::Witness(b"{\"stage\":\"intent\"}".to_vec())),
        ]
        .into_iter()
        .map(|(name, entry)| (PathBuf::from(name), entry))
        .collect();
        assert_eq!(image_root::tree(&root).unwrap(), expected);
        // A changed witness byte, a new directory or a new witness is a different tree; another
        // file's bytes are not compared.
        std::fs::write(attempt.join("intent.json"), b"{\"stage\":\"claimd\"}").unwrap();
        assert_ne!(image_root::tree(&root).unwrap(), expected, "a witness byte");
        std::fs::write(attempt.join("intent.json"), b"{\"stage\":\"intent\"}").unwrap();
        std::fs::create_dir(root.join("lineage/2/other")).unwrap();
        assert_ne!(image_root::tree(&root).unwrap(), expected, "a new directory");
        std::fs::remove_dir(root.join("lineage/2/other")).unwrap();
        std::fs::write(attempt.join("receipt.json"), b"{}").unwrap();
        assert_ne!(image_root::tree(&root).unwrap(), expected, "a new witness");
        std::fs::remove_file(attempt.join("receipt.json")).unwrap();
        std::fs::write(attempt.join("db.vlite"), b"other bytes").unwrap();
        assert_eq!(image_root::tree(&root).unwrap(), expected, "a database is compared by name");
        // A link to a witness, a link to a directory and a FIFO are refused, never followed.
        for special in ["link.json", "link-dir", "pipe"] {
            let path = attempt.join(special);
            match special {
                "link.json" => std::os::unix::fs::symlink(attempt.join("intent.json"), &path).unwrap(),
                "link-dir" => std::os::unix::fs::symlink(&root, &path).unwrap(),
                _ => {
                    let fifo = CString::new(path.as_os_str().as_bytes()).unwrap();
                    // SAFETY: a valid NUL-terminated path.
                    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
                }
            }
            let refused = image_root::tree(&root).expect_err(special);
            assert_eq!(refused.kind(), Kind::Protocol, "{refused}");
            let why = format!("lineage/2/attempt/{special} under the image root is a link or a special file");
            assert!(refused.message().contains(&why), "{special}: {refused}");
            std::fs::remove_file(&path).unwrap();
        }
        assert_eq!(image_root::tree(&root).unwrap(), expected);
        // A witness of exactly 1 MiB is kept whole; one byte more fails.
        let big = attempt.join("big.json");
        std::fs::write(&big, vec![b' '; 1024 * 1024]).unwrap();
        let kept = image_root::tree(&root).unwrap();
        let whole = matches!(kept.get(Path::new("lineage/2/attempt/big.json")), Some(Entry::Witness(bytes)) if bytes.len() == 1024 * 1024);
        assert!(whole, "a 1 MiB witness is kept whole");
        std::fs::write(&big, vec![b' '; 1024 * 1024 + 1]).unwrap();
        let refused = image_root::tree(&root).expect_err("a witness over 1 MiB");
        assert!(refused.message().contains("the witness lineage/2/attempt/big.json exceeds 1 MiB"), "{refused}");
        std::fs::remove_file(&big).unwrap();
        // 4096 entries are kept; one more fails instead of truncating.
        let many = root.join("many");
        std::fs::create_dir(&many).unwrap();
        for index in 0..4096 - expected.len() - 1 {
            std::fs::write(many.join(index.to_string()), b"").unwrap();
        }
        assert_eq!(image_root::tree(&root).unwrap().len(), 4096);
        std::fs::write(many.join("one-more"), b"").unwrap();
        let refused = image_root::tree(&root).expect_err("4097 entries");
        assert!(refused.message().contains("the image root holds over 4096 entries"), "{refused}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

s7_test! {
    /// At finish, a live child with an outstanding barrier is killed, never terminated into a
    /// shutdown that could pause, and finish fails with that problem and retains the evidence.
    /// The child is a disposable start parked at its pre-bind claim on a bootstrapped authority.
    fn finish_kills_a_child_parked_at_an_outstanding_barrier() {
        let mut fixture = Fixture::with_options("finish-parked", no_artifacts()).unwrap();
        let files = fixture.authority_files("parked").unwrap();
        let boot = fixture.bootstrap("boot", &files).unwrap();
        let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: boot.epoch() };
        let capability = fixture.capability("parked").unwrap();
        let mut writer = fixture.spawn_writer("writer", files.disposable().control(&capability)).unwrap();
        let mut control = writer.wait_control(soon(30)).unwrap();
        control.go().unwrap();
        control.wait_attempt(&expected, soon(30)).unwrap();
        let parked = control.arm(BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, NonZeroU32::MIN).unwrap();
        control.continue_attempt().unwrap();
        control.wait_arrival(&parked, soon(30)).unwrap();
        let root = fixture.root().to_path_buf();
        let failed = fixture.finish().expect_err("an outstanding barrier fails finish");
        let why = "still had outstanding barriers or parks at finish, so it was killed: after-claim-before-first-head@1 (armed)";
        assert!(failed.message().contains(why), "{failed}");
        let status = writer.exit_status().unwrap().expect("finish reaped the parked writer");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "killed, never terminated: {status:?}");
        let manifest = read_json(&root.join("manifest.json"));
        assert!(manifest.to_string().contains(why), "{manifest}");
        let entry = manifest["processes"].as_array().unwrap().iter().find(|process| process["label"] == "writer").unwrap();
        assert_eq!((&entry["stopped"], &entry["signals"]), (&json!("kill"), &json!(["KILL"])), "KILL at once, never TERM first");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
s7_test! {
    /// The control's transfer, which rows send while an attempt is parked: refused locally, with
    /// nothing sent, before `continue`, for a view with no ETag and for one of another epoch;
    /// then sent once, conditioned on `show`, with a CAS equal to its readback and to the next
    /// `show` (`check_transferred`), recorded as applied, and never sent again. The attempt is
    /// parked after its restore, before its claim; what it does once released is B03's oracle,
    /// not this test's.
    fn control_transfer_is_conditioned_one_shot_and_read_back() {
        run_case("control-transfer", |fixture| {
            let files = fixture.authority_files("transfer")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: boot.epoch() };
            let capability = fixture.capability("transfer")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            let early = control.prepare_transfer(&boot.recovering).expect_err("before continue");
            assert!(early.message().contains("needs the continued attempt") && early.message().contains("nothing was sent"), "{early}");
            let parked = control.arm(BarrierPoint::AfterRestoreBeforeClaim, BarrierScope::Attempt, NonZeroU32::MIN)?;
            control.continue_attempt()?;
            control.wait_arrival(&parked, soon(30))?;
            let current = fixture.show("show-before", &files)?;
            assert_eq!(current, boot.recovering, "R(E): restored, not yet claimed");
            let no_etag = AuthorityView { etag: None, ..current.clone() };
            let refused = control.prepare_transfer(&no_etag).expect_err("no ETag");
            assert!(refused.message().contains("printed no ETag") && refused.message().contains("nothing was sent"), "{refused}");
            let refused = control.prepare_transfer(&boot.seeded).expect_err("another epoch");
            let why = format!("not this attempt's E={}", boot.epoch());
            assert!(refused.message().contains(&why) && refused.message().contains("nothing was sent"), "{refused}");
            let transfer = control.prepare_transfer(&current)?;
            let after = fixture.show("show-after", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &after), Ok(()));
            assert_eq!((after.epoch, after.base.as_ref()), (boot.epoch() + 1, Some(boot.base())), "T(H1)");
            let again = control.prepare_transfer(&after).expect_err("one shot");
            assert!(again.message().contains("one-shot") && again.message().contains("nothing was sent"), "{again}");
            assert_eq!(a.handle().ledger().expect("A's control ledger").summary()["transfer"], "applied");
            control.release(&parked, soon(30))?;
            a.wait_exit(soon(30))?;
            Ok(())
        });
    }
}

// S3 requests 6 and 10: the data port sends any of six methods, with a JSON
// body or none, and a HEAD response ends at its headers; a read-only Blob
// view lists and reads exactly the fixture's own two containers.

/// A writer's data port and the request ID each of its calls must carry.
struct Sequenced {
    port: DataPort,
    pid: u32,
    calls: u64,
}

impl Sequenced {
    /// The next call, which must take `<pid>-<calls + 1>`.
    fn call(&mut self, request: &RequestSpec) -> HarnessResult<HttpObservation> {
        self.calls += 1;
        let id = format!("{}-{}", self.pid, self.calls);
        assert_eq!(self.port.next_request_id()?, id, "the next request ID");
        let observed = self.port.call(request, soon(10))?;
        assert_eq!(
            (observed.counter, observed.request_id.as_str()),
            (self.calls, id.as_str()),
            "{observed:?}"
        );
        Ok(observed)
    }

    /// The same through a pending call.
    fn pending(&mut self, request: &RequestSpec) -> HarnessResult<HttpObservation> {
        self.calls += 1;
        let observed = self.port.begin_call(request, soon(10))?.finish(soon(10))?;
        assert_eq!(observed.counter, self.calls, "{observed:?}");
        Ok(observed)
    }
}

/// The `error.code` of a JSON error answer.
fn error_code(observed: &HttpObservation) -> Option<String> {
    observed.json().ok()?["error"]["code"]
        .as_str()
        .map(str::to_owned)
}

/// A loopback fake server's answer to one connection, and whether it then
/// holds the connection open until the test releases it.
struct Canned {
    answer: Vec<u8>,
    hold: bool,
}

impl Canned {
    fn closing(answer: impl Into<Vec<u8>>) -> Self {
        Self {
            answer: answer.into(),
            hold: false,
        }
    }

    fn held(answer: impl Into<Vec<u8>>) -> Self {
        Self {
            answer: answer.into(),
            hold: true,
        }
    }
}

/// A loopback fake server that answers one connection per canned answer, in
/// order, and returns the request heads it read. A held connection stays
/// open until the test sends on the release channel, or 30 s pass.
fn fake_server(
    canned: Vec<Canned>,
) -> (
    SocketAddr,
    mpsc::Sender<()>,
    std::thread::JoinHandle<Vec<String>>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (release, released) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut heads = Vec::new();
        for Canned { answer, hold } in canned {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut chunk = [0; 4096];
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk).unwrap() {
                    0 => break,
                    count => head.extend_from_slice(&chunk[..count]),
                }
            }
            stream.write_all(&answer).unwrap();
            if hold {
                let _ = released.recv_timeout(Duration::from_secs(30));
            }
            heads.push(String::from_utf8(head).unwrap());
        }
        heads
    });
    (address, release, server)
}

/// A loopback fake writer for request 7. It reads the first connection's request and reports
/// that arrival, answers each later connection at once, in order, and answers the first one
/// last. It returns the request lines it read, the first one first.
fn deferring_server(
    first: Vec<u8>,
    later: Vec<Vec<u8>>,
) -> (
    SocketAddr,
    mpsc::Receiver<()>,
    std::thread::JoinHandle<Vec<String>>,
) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (arrived, arrival) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let request_line = |stream: &mut TcpStream| {
            let mut head = Vec::new();
            let mut chunk = [0; 4096];
            while !head.windows(4).any(|window| window == b"\r\n\r\n") {
                match stream.read(&mut chunk).unwrap() {
                    0 => break,
                    count => head.extend_from_slice(&chunk[..count]),
                }
            }
            let head = String::from_utf8(head).unwrap();
            head.lines().next().unwrap_or_default().to_owned()
        };
        let (mut held, _) = listener.accept().unwrap();
        let mut lines = vec![request_line(&mut held)];
        let _ = arrived.send(());
        for answer in later {
            let (mut stream, _) = listener.accept().unwrap();
            lines.push(request_line(&mut stream));
            stream.write_all(&answer).unwrap();
        }
        let _ = held.write_all(&first);
        lines
    });
    (address, arrival, server)
}

/// A 200 that carries exactly `body`, with `headers`.
fn ok_with(headers: &str, body: &[u8]) -> Vec<u8> {
    let mut answer = format!(
        "HTTP/1.1 200 OK\r\n{headers}content-length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    answer.extend_from_slice(body);
    answer
}

/// One List Blobs page as Azurite writes it, for a fake service.
fn listing_page(
    container: &str,
    prefix: &str,
    marker: Option<&str>,
    names: &[&str],
    next: Option<&str>,
) -> Vec<u8> {
    let blobs: String = names
        .iter()
        .map(|name| {
            format!(
                "<Blob><Name>{name}</Name><Properties><Etag>0x8D{}</Etag>\
                 <Content-Length>{}</Content-Length></Properties></Blob>",
                name.len(),
                name.len()
            )
        })
        .collect();
    let marker = marker.map_or("<Marker/>".to_owned(), |marker| {
        format!("<Marker>{marker}</Marker>")
    });
    let next = next.map_or("<NextMarker/>".to_owned(), |next| {
        format!("<NextMarker>{next}</NextMarker>")
    });
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><EnumerationResults \
         ServiceEndpoint=\"http://127.0.0.1:10000/devstoreaccount1\" ContainerName=\"{container}\">\
         <Prefix>{prefix}</Prefix>{marker}<MaxResults>1</MaxResults><Blobs>{blobs}</Blobs>{next}\
         </EnumerationResults>"
    );
    ok_with("content-type: application/xml\r\n", xml.as_bytes())
}

/// A List Blobs page of two blobs, the second named with every entity.
const LISTING: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
    r#"<EnumerationResults ServiceEndpoint="http://127.0.0.1:10000/devstoreaccount1" ContainerName="dd009-c-data">"#,
    "<Prefix>s7/x/</Prefix><Marker>m0</Marker><MaxResults>2</MaxResults><Blobs>",
    "<Blob><Name>s7/x/a.json</Name><Properties><Creation-Time>Thu, 03 Dec 2026 16:57:14 GMT</Creation-Time>",
    "<Last-Modified>Thu, 03 Dec 2026 16:57:14 GMT</Last-Modified><Etag>0x1FD6BBA4857A220</Etag>",
    "<Content-Length>18</Content-Length><Content-Type>application/octet-stream</Content-Type>",
    "<BlobType>BlockBlob</BlobType><LeaseStatus>unlocked</LeaseStatus></Properties></Blob>",
    "<Blob><Name>s7/x/b c&amp;d&lt;e&gt;&apos;f&quot;.json</Name><Properties><Etag>0x1FF662FF4BA2B90</Etag>",
    "<Content-Length>0</Content-Length></Properties></Blob>",
    "</Blobs><NextMarker>eyJ2IjoxfQ</NextMarker></EnumerationResults>",
);

s7_test! {
    /// S3 request 6: every method, on any origin-form path, with a JSON body
    /// (`Content-Type: application/json`) or none (`Content-Length: 0` and no type). The
    /// convenience constructors are exactly those requests, and every method refuses the
    /// same paths.
    fn data_port_requests_encode_each_method_with_and_without_a_json_body() {
        let at = address("127.0.0.1:43210");
        let text = |request: &RequestSpec| String::from_utf8(request.encode(at).unwrap()).unwrap();
        let body = json!({"k": [1, "x"]});
        let methods = [(Method::Get, "GET"), (Method::Head, "HEAD"), (Method::Post, "POST"), (Method::Put, "PUT"), (Method::Delete, "DELETE"), (Method::Patch, "PATCH")];
        assert_eq!(Method::ALL, methods.map(|(method, _)| method), "every method, once");
        for (method, token) in methods {
            assert_eq!(method.as_str(), token);
            let empty = RequestSpec::new(method, "/v1/a/b?c=d");
            assert_eq!(empty.method(), method);
            assert_eq!(text(&empty), format!("{token} /v1/a/b?c=d HTTP/1.1\r\nHost: 127.0.0.1:43210\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"));
            let with_body = empty.json(&body);
            assert_eq!(with_body.method(), method);
            assert_eq!(
                text(&with_body),
                format!("{token} /v1/a/b?c=d HTTP/1.1\r\nHost: 127.0.0.1:43210\r\nConnection: close\r\nContent-Length: 13\r\nContent-Type: application/json\r\n\r\n{{\"k\":[1,\"x\"]}}")
            );
            for refused in ["", "v1/x", "/a b", "/a\tb", "/a\r\nX-Injected: 1", "/a\u{7f}"] {
                let error = RequestSpec::new(method, refused).json(&body).encode(at).unwrap_err();
                assert_eq!(error.kind(), Kind::DataPort, "{token} {refused:?}");
                assert!(error.message().contains("invalid request path"), "{error}");
            }
        }
        for (convenience, general) in [
            (RequestSpec::get("/health"), RequestSpec::new(Method::Get, "/health")),
            (RequestSpec::head("/health"), RequestSpec::new(Method::Head, "/health")),
            (RequestSpec::delete("/v1/vectors/7"), RequestSpec::new(Method::Delete, "/v1/vectors/7")),
            (RequestSpec::post_empty("/v1/admin/cloud-backup/run"), RequestSpec::new(Method::Post, "/v1/admin/cloud-backup/run")),
            (RequestSpec::post_json("/v1/search", &body), RequestSpec::new(Method::Post, "/v1/search").json(&body)),
            (RequestSpec::put_json("/v1/vectors/7", &body), RequestSpec::new(Method::Put, "/v1/vectors/7").json(&body)),
        ] {
            assert_eq!((convenience.method(), text(&convenience)), (general.method(), text(&general)));
        }
    }
}

s7_test! {
    /// A HEAD response ends at its headers: its observation has an empty body at once, never
    /// waiting for the body its Content-Length announces (the fake server holds the connection
    /// open), and any byte after its headers is a protocol error, not a body. Its x-request-id
    /// advances and is validated like any call's, pending or not, and a GET still reads the
    /// body the same headers announce.
    fn head_responses_end_at_their_headers_and_never_wait_for_a_body() {
        let head = |id: &str, after: &str| format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 15\r\nx-request-id: {id}\r\n\r\n{after}");
        let (address, release, server) = fake_server(vec![
            Canned::held(head("4242-1", "")),
            Canned::held(head("4242-2", "")),
            Canned::closing(head("4242-3", r#"{"status":"ok"}"#)),
            Canned::closing(head("4242-9", "")),
            Canned::held(head("4343-1", r#"{"status":"ok"}"#)),
        ]);
        let port = DataPort::new(address, 4242).unwrap();
        let started = Instant::now();
        let observed = port.call(&RequestSpec::head("/health"), soon(10)).unwrap();
        let elapsed = started.elapsed();
        release.send(()).unwrap();
        assert!(elapsed < Duration::from_secs(3), "a HEAD never waits for its announced body: {elapsed:?}");
        assert_eq!((observed.status, observed.header("content-length"), observed.body.as_slice()), (200, Some("15"), &b""[..]));
        assert_eq!((observed.counter, observed.request_id.as_str()), (1, "4242-1"));
        let started = Instant::now();
        let observed = port.begin_call(&RequestSpec::head("/health"), soon(10)).unwrap().finish(soon(10)).unwrap();
        let elapsed = started.elapsed();
        release.send(()).unwrap();
        assert!(elapsed < Duration::from_secs(3), "a pending HEAD never waits either: {elapsed:?}");
        assert_eq!((observed.counter, observed.body.len()), (2, 0));
        let get = port.call(&RequestSpec::get("/health"), soon(10)).unwrap();
        assert_eq!((get.counter, get.body.as_slice()), (3, &br#"{"status":"ok"}"#[..]));
        let skipped = port.call(&RequestSpec::head("/health"), soon(10)).unwrap_err();
        assert_eq!(skipped.kind(), Kind::DataPort);
        assert!(skipped.message().contains("4242-9") && skipped.message().contains("4242-4"), "{skipped}");
        assert!(port.next_request_id().is_err(), "a mismatched HEAD refuses the port like any call");
        let trailing = DataPort::new(address, 4343).unwrap();
        let refused = trailing.call(&RequestSpec::head("/health"), soon(10)).unwrap_err();
        release.send(()).unwrap();
        assert_eq!(refused.kind(), Kind::DataPort);
        assert!(refused.message().contains("15 bytes after the headers of a HEAD response"), "{refused}");
        let heads = server.join().unwrap();
        let lines: Vec<&str> = heads.iter().map(|head| head.lines().next().unwrap_or_default()).collect();
        assert_eq!(lines, ["HEAD /health HTTP/1.1", "HEAD /health HTTP/1.1", "GET /health HTTP/1.1", "HEAD /health HTTP/1.1", "HEAD /health HTTP/1.1"]);
    }
}

s7_test! {
    /// Request 7, against a fake writer that answers a held first call last. A call beside a
    /// pending one is refused until an arrival shows that the pending call reached the writer:
    /// a request-scoped arrival on its own predicted ID, or an arrival at the attempt's own
    /// site that the row declares only that call can reach. An arrival of another request or
    /// child, or at the other kind of site, is refused and leaves the port busy, and so is a
    /// second one. Calls beside it then take the IDs after its own, a pending call beside it
    /// still holds the port, and the first call must still answer with its own ID. Its answer
    /// with another ID, a call beside it answering with its ID (a wrong exclusive claim), or
    /// the call dropped unfinished refuses the port.
    fn data_port_calls_beside_a_pending_request_only_after_its_arrival() {
        let answer = |status: &str, id: &str| format!("HTTP/1.1 {status}\r\nx-request-id: {id}\r\ncontent-length: 0\r\n\r\n").into_bytes();
        let at = |pid: u32, request: Option<&str>| {
            let barrier = if request.is_some() { BarrierPoint::BeforeNewWriteAdmission } else { BarrierPoint::AfterFirstHeadBeforeReady };
            Arrival::self_test(pid, barrier, request)
        };
        let run = RequestSpec::post_empty("/v1/admin/cloud-backup/run");
        let ready = RequestSpec::get("/ready");
        let busy = |port: &DataPort| {
            let refused = port.call(&ready, soon(10)).unwrap_err();
            assert!(refused.kind() == Kind::DataPort && refused.message().contains("is busy"), "{refused}");
        };
        // A request-scoped arrival on the pending call's own ID.
        let later = vec![answer("200 OK", "4242-2"), answer("503 Service Unavailable", "4242-3"), answer("200 OK", "4242-4")];
        let (address, arrival, server) = deferring_server(answer("201 Created", "4242-1"), later);
        let port = DataPort::new(address, 4242).unwrap();
        let mut pending = port.begin_call(&run, soon(20)).unwrap();
        assert_eq!(pending.request_id(), "4242-1");
        arrival.recv_timeout(Duration::from_secs(10)).unwrap();
        busy(&port);
        for (wrong, why) in [
            (at(4242, Some("4242-2")), "names request 4242-2, not this call's 4242-1"),
            (at(4343, Some("4242-1")), "pid 4343's"),
            (at(4242, None), "the attempt's own site"),
        ] {
            let refused = pending.arrived(&wrong).unwrap_err();
            assert!(refused.kind() == Kind::DataPort && refused.message().contains(why), "{refused}");
            busy(&port);
        }
        let refused = pending.arrived_at_exclusive_site(&at(4242, Some("4242-1"))).unwrap_err();
        assert!(refused.kind() == Kind::DataPort && refused.message().contains("arrived checks"), "{refused}");
        busy(&port);
        assert_eq!(port.next_request_id().unwrap(), "4242-1");
        pending.arrived(&at(4242, Some("4242-1"))).unwrap();
        assert_eq!(port.next_request_id().unwrap(), "4242-2");
        let beside = port.call(&ready, soon(10)).unwrap();
        assert_eq!((beside.status, beside.request_id.as_str(), beside.counter), (200, "4242-2", 2));
        let again = pending.arrived(&at(4242, Some("4242-1"))).unwrap_err();
        assert!(again.kind() == Kind::DataPort && again.message().contains("already shown"), "{again}");
        let beside = port.call(&RequestSpec::get("/v1/vectors/1"), soon(10)).unwrap();
        assert_eq!((beside.status, beside.request_id.as_str(), beside.counter), (503, "4242-3", 3));
        let health = port.begin_call(&RequestSpec::get("/health"), soon(20)).unwrap();
        assert_eq!(health.request_id(), "4242-4");
        let finished = pending.finish(soon(10)).unwrap();
        assert_eq!((finished.status, finished.request_id.as_str(), finished.counter), (201, "4242-1", 1));
        busy(&port);
        let health = health.finish(soon(10)).unwrap();
        assert_eq!((health.status, health.request_id.as_str(), health.counter), (200, "4242-4", 4));
        assert_eq!(port.next_request_id().unwrap(), "4242-5");
        let lines = server.join().unwrap();
        assert_eq!(lines, ["POST /v1/admin/cloud-backup/run HTTP/1.1", "GET /ready HTTP/1.1", "GET /v1/vectors/1 HTTP/1.1", "GET /health HTTP/1.1"]);
        // The pending call answers with another ID than its own.
        let (address, arrival, server) = deferring_server(answer("201 Created", "4242-3"), vec![answer("200 OK", "4242-2")]);
        let port = DataPort::new(address, 4242).unwrap();
        let mut pending = port.begin_call(&run, soon(20)).unwrap();
        arrival.recv_timeout(Duration::from_secs(10)).unwrap();
        pending.arrived(&at(4242, Some("4242-1"))).unwrap();
        assert_eq!(port.call(&ready, soon(10)).unwrap().counter, 2);
        let refused = pending.finish(soon(10)).unwrap_err();
        assert!(refused.kind() == Kind::DataPort && refused.message().contains("4242-3 is not the expected counter 4242-1"), "{refused}");
        assert!(port.next_request_id().is_err(), "the port is refused");
        server.join().unwrap();
        // A wrong exclusive claim: the call beside it answers with the pending call's ID.
        let (address, arrival, server) = deferring_server(answer("201 Created", "4242-2"), vec![answer("200 OK", "4242-1")]);
        let port = DataPort::new(address, 4242).unwrap();
        let mut pending = port.begin_call(&run, soon(20)).unwrap();
        arrival.recv_timeout(Duration::from_secs(10)).unwrap();
        pending.arrived_at_exclusive_site(&at(4242, None)).unwrap();
        let refused = port.call(&ready, soon(10)).unwrap_err();
        assert!(refused.kind() == Kind::DataPort && refused.message().contains("4242-1 is not the expected counter 4242-2"), "{refused}");
        assert!(port.next_request_id().is_err(), "the port is refused");
        let _ = pending.finish(soon(10));
        server.join().unwrap();
        // The pending call dropped unfinished after its arrival.
        let (address, arrival, server) = deferring_server(answer("201 Created", "4242-1"), vec![answer("200 OK", "4242-2")]);
        let port = DataPort::new(address, 4242).unwrap();
        let mut pending = port.begin_call(&run, soon(20)).unwrap();
        arrival.recv_timeout(Duration::from_secs(10)).unwrap();
        pending.arrived(&at(4242, Some("4242-1"))).unwrap();
        assert_eq!(port.call(&ready, soon(10)).unwrap().counter, 2);
        drop(pending);
        let refused = port.next_request_id().unwrap_err();
        assert!(refused.kind() == Kind::DataPort && refused.message().contains("dropped without finish"), "{refused}");
        server.join().unwrap();
    }
}

s7_test! {
    /// S3 request 6 on a plain local legacy writer: each of the six methods, with a JSON body
    /// or none, gets the exact status and `error.code` its route defines (`src/server.rs`). A
    /// HEAD answers its GET route's status and announced length with no body, pending too. A
    /// route without the method answers 405: with the JSON code where the router installs its
    /// fallback (`/health`), bare with `Allow` elsewhere (the archive trigger). Every call
    /// takes the next request ID.
    fn data_port_sends_every_method_with_a_json_body_or_none() {
        run_case("data-port-methods", |fixture| {
            let mut writer = fixture.spawn_writer("methods", legacy(fixture, "methods"))?;
            let mut port = Sequenced { port: writer.wait_listening(soon(30))?, pid: writer.pid(), calls: 0 };
            let health = port.call(&RequestSpec::get("/health"))?;
            assert_eq!((health.status, health.body.as_slice()), (200, &br#"{"status":"ok"}"#[..]));
            for head in [port.call(&RequestSpec::head("/health"))?, port.pending(&RequestSpec::head("/health"))?] {
                assert_eq!((head.status, head.header("content-length"), head.body.len()), (200, Some("15"), 0), "{head:?}");
            }
            // PUT with a JSON body: 204, an ETag and no body.
            let put = port.call(&RequestSpec::put_json("/v1/vectors/7", &json!({"vector": [1.0, 2.0]})))?;
            assert_eq!((put.status, put.body.len()), (204, 0), "{put:?}");
            assert!(put.header("etag").is_some(), "{put:?}");
            // POST with a JSON body: an exact search.
            let search = port.call(&RequestSpec::post_json("/v1/search", &json!({"vector": [1.0, 2.0], "k": 1})))?;
            assert_eq!(search.status, 200, "{search:?}");
            let hits = search.json()?["hits"].as_array().cloned().unwrap_or_default();
            assert_eq!(hits.iter().map(|hit| hit["id"].clone()).collect::<Vec<_>>(), [json!("7")], "{search:?}");
            // PATCH with a JSON body, parsed and then refused: a format-4 file has no metadata updates.
            let patch = RequestSpec::new(Method::Patch, "/v1/vectors/7/metadata").json(&json!({"metadata": {"color": {"type": "string", "value": "red"}}}));
            let patched = port.call(&patch)?;
            assert_eq!((patched.status, error_code(&patched).as_deref()), (409, Some("upgrade_required")), "{patched:?}");
            // DELETE with no body; then GET's 404, and HEAD's with its announced length and no body.
            let deleted = port.call(&RequestSpec::delete("/v1/vectors/7"))?;
            assert_eq!((deleted.status, deleted.json()?), (200, json!({"deleted": true})), "{deleted:?}");
            let missing = port.call(&RequestSpec::get("/v1/vectors/7"))?;
            assert_eq!((missing.status, error_code(&missing).as_deref()), (404, Some("not_found")), "{missing:?}");
            let length = missing.body.len().to_string();
            let head = port.call(&RequestSpec::head("/v1/vectors/7"))?;
            assert_eq!((head.status, head.header("content-length"), head.body.len()), (404, Some(length.as_str()), 0), "{head:?}");
            // POST with no body: the archive trigger, which a writer without cloud backup refuses.
            let run = port.call(&RequestSpec::post_empty("/v1/admin/cloud-backup/run"))?;
            assert_eq!((run.status, error_code(&run).as_deref()), (409, Some("admin_directory_disabled")), "{run:?}");
            // Wrong methods.
            for method in [Method::Post, Method::Put, Method::Delete, Method::Patch] {
                let wrong = port.call(&RequestSpec::new(method, "/health"))?;
                assert_eq!((wrong.status, error_code(&wrong).as_deref(), wrong.header("allow")), (405, Some("method_not_allowed"), Some("GET,HEAD")), "{wrong:?}");
            }
            for method in [Method::Get, Method::Head, Method::Put, Method::Delete, Method::Patch] {
                let wrong = port.call(&RequestSpec::new(method, "/v1/admin/cloud-backup/run"))?;
                assert_eq!((wrong.status, wrong.header("allow"), wrong.body.len()), (405, Some("POST"), 0), "{wrong:?}");
            }
            assert_eq!(port.port.next_request_id()?, format!("{}-{}", port.pid, port.calls + 1));
            Ok(())
        });
    }
}

s7_test! {
    /// The List Blobs parser: the five XML entities unescaped in names, the ETag quoted as its
    /// header carries it, the next page's marker (none when `NextMarker` is empty or missing),
    /// an empty page, and a refusal, never a partial page, for a malformed or unexpected
    /// document.
    fn blob_listing_xml_parses_strictly_with_entities_and_markers() {
        let query = ListQuery { container: "dd009-c-data", prefix: "s7/x/", marker: Some("m0"), max_results: Some(2) };
        let parse = |xml: &str, query: &ListQuery| blob::parse_list_page(xml.as_bytes(), query);
        let expected = ListPage {
            blobs: vec![
                BlobItem { name: "s7/x/a.json".into(), etag: "\"0x1FD6BBA4857A220\"".into(), length: 18 },
                BlobItem { name: "s7/x/b c&d<e>'f\".json".into(), etag: "\"0x1FF662FF4BA2B90\"".into(), length: 0 },
            ],
            next_marker: Some("eyJ2IjoxfQ".into()),
        };
        assert_eq!(parse(LISTING, &query).unwrap(), expected);
        for last in ["<NextMarker/>", "<NextMarker></NextMarker>", "<NextMarker />", ""] {
            let page = parse(&LISTING.replace("<NextMarker>eyJ2IjoxfQ</NextMarker>", last), &query).unwrap();
            assert_eq!(page, ListPage { next_marker: None, ..expected.clone() }, "{last:?}");
        }
        // An empty page, with a byte-order mark and whitespace between the elements.
        let empty = "\u{feff}<?xml version=\"1.0\"?>\n<EnumerationResults ContainerName=\"dd009-c-data\">\n  <Prefix>s7/none/</Prefix>\n  <Marker/>\n  <MaxResults>5000</MaxResults>\n  <Blobs/>\n  <NextMarker/>\n</EnumerationResults>\n";
        let none = ListQuery { prefix: "s7/none/", marker: None, max_results: None, ..query };
        assert_eq!(parse(empty, &none).unwrap(), ListPage { blobs: vec![], next_marker: None });
        let refused = |xml: &[u8], query: &ListQuery, why: &str| {
            let error = blob::parse_list_page(xml, query).expect_err(why);
            assert_eq!(error.kind(), Kind::Protocol, "{why}: {error}");
            assert!(error.message().contains("malformed or unexpected"), "{why}: {error}");
            error
        };
        for (why, from, to) in [
            ("a truncated document", "</EnumerationResults>", ""),
            ("a mismatched end tag", "</Blobs>", "</Blob>"),
            ("another root", "EnumerationResults", "Enumeration"),
            ("another container", "ContainerName=\"dd009-c-data\"", "ContainerName=\"dd009-c-coord\""),
            ("no container", " ContainerName=\"dd009-c-data\"", ""),
            ("an unknown attribute", "ContainerName=", "Version=\"1\" ContainerName="),
            ("a repeated attribute", "ContainerName=", "ServiceEndpoint=\"x\" ContainerName="),
            ("another prefix", "<Prefix>s7/x/</Prefix>", "<Prefix>s7/</Prefix>"),
            ("another marker", "<Marker>m0</Marker>", "<Marker/>"),
            ("another page size", "<MaxResults>2</MaxResults>", "<MaxResults>3</MaxResults>"),
            ("a second blob list", "</Blobs>", "</Blobs><Blobs/>"),
            ("a delimiter", "<Blobs>", "<Delimiter>/</Delimiter><Blobs>"),
            ("a blob prefix", "<Blobs>", "<Blobs><BlobPrefix><Name>s7/x/d/</Name></BlobPrefix>"),
            ("a snapshot", "<Name>s7/x/a.json</Name>", "<Name>s7/x/a.json</Name><Snapshot>2026-12-03T16:57:14Z</Snapshot>"),
            ("an encoded name", "<Name>s7/x/a.json</Name>", "<Name Encoded=\"true\">s7/x/a.json</Name>"),
            ("a second name", "<Name>s7/x/a.json</Name>", "<Name>s7/x/a.json</Name><Name>s7/x/c</Name>"),
            ("no name", "<Name>s7/x/a.json</Name>", ""),
            ("an empty name", "<Name>s7/x/a.json</Name>", "<Name></Name>"),
            ("a name outside the prefix", "<Name>s7/x/a.json</Name>", "<Name>s7/y/a.json</Name>"),
            ("no properties", "<Properties><Etag>0x1FF662FF4BA2B90</Etag><Content-Length>0</Content-Length></Properties>", ""),
            ("no ETag", "<Etag>0x1FD6BBA4857A220</Etag>", ""),
            ("an empty ETag", "<Etag>0x1FD6BBA4857A220</Etag>", "<Etag/>"),
            ("a quoted ETag", "<Etag>0x1FD6BBA4857A220</Etag>", "<Etag>&quot;0x1FD6BBA4857A220&quot;</Etag>"),
            ("a second ETag", "<Etag>0x1FD6BBA4857A220</Etag>", "<Etag>0x1FD6BBA4857A220</Etag><Etag>0x1</Etag>"),
            ("no length", "<Content-Length>18</Content-Length>", ""),
            ("a negative length", "<Content-Length>18</Content-Length>", "<Content-Length>-18</Content-Length>"),
            ("a padded length", "<Content-Length>18</Content-Length>", "<Content-Length>018</Content-Length>"),
            ("a fractional length", "<Content-Length>18</Content-Length>", "<Content-Length>1.8</Content-Length>"),
            ("a second length", "<Content-Length>18</Content-Length>", "<Content-Length>18</Content-Length><Content-Length>18</Content-Length>"),
            ("a nested property", "<BlobType>BlockBlob</BlobType>", "<BlobType><Block/></BlobType>"),
            ("an unknown entity", "&amp;d", "&nbsp;d"),
            ("a character reference", "&amp;d", "&#38;d"),
            ("a bare ampersand", "&amp;d", "&d"),
            ("a comment", "<Blobs>", "<Blobs><!-- x -->"),
            ("a CDATA section", "<Prefix>s7/x/</Prefix>", "<Prefix><![CDATA[s7/x/]]></Prefix>"),
            ("a doctype", "<EnumerationResults ", "<!DOCTYPE x><EnumerationResults "),
            ("a processing instruction", "<Blobs>", "<Blobs><?x y?>"),
            ("mixed content", "<Blobs>", "<Blobs>text"),
            ("text in a blob", "<Blob><Name>s7/x/a.json", "<Blob>text<Name>s7/x/a.json"),
            ("content after the root", "</EnumerationResults>", "</EnumerationResults><x/>"),
        ] {
            let count = if from == "EnumerationResults" { 2 } else { 1 };
            assert_eq!(LISTING.matches(from).count(), count, "{why}: {from}");
            refused(LISTING.replace(from, to).as_bytes(), &query, why);
        }
        let nested = format!("<LeaseStatus>{}{}</LeaseStatus>", "<a>".repeat(20), "</a>".repeat(20));
        let deep = refused(LISTING.replace("<LeaseStatus>unlocked</LeaseStatus>", &nested).as_bytes(), &query, "a deep nest");
        assert!(deep.message().contains("deeper than 16"), "{deep}");
        let mut invalid = LISTING.as_bytes().to_vec();
        invalid[LISTING.find("a.json").unwrap()] = 0xff;
        refused(&invalid, &query, "not UTF-8");
        let start = LISTING.find("<Blobs>").unwrap();
        let end = LISTING.find("<NextMarker>").unwrap();
        refused(format!("{}{}", &LISTING[..start], &LISTING[end..]).as_bytes(), &query, "no blob list");
        let one = ListQuery { max_results: Some(1), ..query };
        refused(LISTING.replace("<MaxResults>2</MaxResults>", "<MaxResults>1</MaxResults>").as_bytes(), &one, "more blobs than the page size");
        refused(LISTING.replace("<Marker>m0</Marker>", "<Marker>m1</Marker>").as_bytes(), &query, "another marker echo");
    }
}

s7_test! {
    /// The read-only view against a loopback fake service. A get sends the name percent-encoded
    /// with `/` kept, SharedKey-signed, and needs a 200 whose body is exactly its
    /// Content-Length, within the cap, with one strong ETag. A listing follows NextMarker and
    /// fails whole, never partially, on a failed page, a repeated name or a marker that does not
    /// advance. A container other than the pair's two is refused before anything is sent. The
    /// canonicalized resource lowercases and sorts its parameters, one per line.
    fn blob_reader_refuses_short_bodies_partial_lists_and_stuck_markers() {
        assert_eq!(
            blob::canonicalized_resource("/devstoreaccount1/c", &[("restype", "container"), ("comp", "list"), ("Prefix", "s7/x y/"), ("maxresults", "1"), ("marker", "m=1&n")]),
            "/devstoreaccount1/devstoreaccount1/c\ncomp:list\nmarker:m=1&n\nmaxresults:1\nprefix:s7/x y/\nrestype:container"
        );
        assert_eq!(blob::canonicalized_resource("/devstoreaccount1/c/s7/a%20b", &[]), "/devstoreaccount1/devstoreaccount1/c/s7/a%20b");
        assert_eq!(blob::percent_encode("s7/x/b c&d<e>'f\"+%=?#~.-_\u{e9}", true), "s7/x/b%20c%26d%3Ce%3E%27f%22%2B%25%3D%3F%23~.-_%C3%A9");
        assert_eq!(blob::percent_encode("s7/x/", false), "s7%2Fx%2F");
        let pair = ContainerPair::fresh().unwrap();
        let data = pair.data().to_owned();
        let page = |marker: Option<&str>, names: &[&str], next: Option<&str>| listing_page(&data, "s7/x/", marker, names, next);
        let etag = "etag: \"0x8D1\"\r\n";
        let (address, _release, server) = fake_server(vec![
            Canned::closing(ok_with(etag, b"hello")),
            Canned::closing(b"HTTP/1.1 200 OK\r\netag: \"0x8D1\"\r\ncontent-length: 10\r\n\r\nhello".to_vec()),
            Canned::closing(b"HTTP/1.1 200 OK\r\netag: \"0x8D1\"\r\ncontent-length: 3\r\n\r\nhello".to_vec()),
            Canned::closing(b"HTTP/1.1 200 OK\r\netag: \"0x8D1\"\r\ntransfer-encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n".to_vec()),
            Canned::closing(ok_with("", b"hello")),
            Canned::closing(ok_with("etag: W/\"0x8D1\"\r\n", b"hello")),
            Canned::closing(ok_with("etag: \"0x8D1\"\r\netag: \"0x8D2\"\r\n", b"hello")),
            Canned::closing(b"HTTP/1.1 404 The specified blob does not exist.\r\nx-ms-error-code: BlobNotFound\r\ncontent-length: 0\r\n\r\n".to_vec()),
            Canned::closing(ok_with(etag, b"hello")),
            Canned::closing(page(None, &["s7/x/a"], Some("m1"))),
            Canned::closing(page(Some("m1"), &["s7/x/b"], None)),
            Canned::closing(page(None, &["s7/x/a"], Some("m1"))),
            Canned::closing(b"HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n".to_vec()),
            Canned::closing(page(None, &["s7/x/a"], Some("m1"))),
            Canned::closing(page(Some("m1"), &["s7/x/b"], Some("m1"))),
            Canned::closing(page(None, &["s7/x/a"], Some("m1"))),
            Canned::closing(page(Some("m1"), &["s7/x/a"], None)),
        ]);
        let emulator = gate_with(Some(&format!("http://{address}/devstoreaccount1")), None).0.unwrap();
        let client = BlobClient::new(&emulator);
        let reader = BlobReader::new(&client, &pair, soon(60));
        let name = "s7/x/b c&d.json";
        assert_eq!(reader.get(&data, name).unwrap(), BlobObject { bytes: b"hello".to_vec(), etag: "\"0x8D1\"".into() });
        for (why, needle) in [
            ("a short body", "5 bytes, not its Content-Length 10"),
            ("a long body", "5 bytes, not its Content-Length 3"),
            ("a chunked body", "exactly one Content-Length"),
            ("no ETag", "one strong ETag"),
            ("a weak ETag", "one strong ETag"),
            ("two ETags", "one strong ETag"),
            ("a 404", "answered 404 (BlobNotFound), not 200"),
        ] {
            let error = reader.get(&data, name).expect_err(why);
            assert_eq!(error.kind(), Kind::Containers, "{why}: {error}");
            assert!(error.message().contains(needle), "{why}: {error}");
        }
        let capped = reader.clone().with_max_blob(4).get(&data, name).unwrap_err();
        assert!(capped.message().contains("exceeds the 4-byte cap"), "{capped}");
        let paged = reader.clone().with_page_size(NonZeroU32::MIN);
        let names = |items: Vec<BlobItem>| items.into_iter().map(|item| item.name).collect::<Vec<_>>();
        assert_eq!(names(paged.list(&data, "s7/x/").unwrap()), ["s7/x/a", "s7/x/b"]);
        for (why, needle) in [("a failed page", "answered 503, not 200"), ("a stuck marker", "did not advance"), ("a repeated name", "repeats s7/x/a")] {
            let error = paged.list(&data, "s7/x/").expect_err(why);
            assert!(error.message().contains(needle), "{why}: {error}");
        }
        let journal = client.journal();
        for foreign in [format!("{data}x"), "dd009-other-coord".into(), pair.id().to_owned(), String::new()] {
            assert_eq!(reader.list(&foreign, "s7/x/").unwrap_err().kind(), Kind::Fixture, "{foreign:?}");
            assert_eq!(reader.get(&foreign, name).unwrap_err().kind(), Kind::Fixture, "{foreign:?}");
        }
        assert_eq!(client.journal(), journal, "a refused call journals nothing");
        let heads = server.join().unwrap();
        let lines: Vec<&str> = heads.iter().map(|head| head.lines().next().unwrap_or_default()).collect();
        let get = format!("GET /devstoreaccount1/{data}/s7/x/b%20c%26d.json HTTP/1.1");
        let first = format!("GET /devstoreaccount1/{data}?restype=container&comp=list&prefix=s7%2Fx%2F&maxresults=1 HTTP/1.1");
        let next = format!("GET /devstoreaccount1/{data}?restype=container&comp=list&prefix=s7%2Fx%2F&maxresults=1&marker=m1 HTTP/1.1");
        assert_eq!(lines[..9], vec![get.as_str(); 9][..]);
        assert_eq!(lines[9..], [&first, &next, &first, &next, &first, &next, &first, &next].map(String::as_str));
        assert_eq!(journal.len(), heads.len(), "every request is journaled: {journal:?}");
        for head in &heads {
            assert!(head.contains("\r\nx-ms-version: 2021-08-06\r\n") && head.contains("\r\nAuthorization: SharedKey devstoreaccount1:"), "{head}");
        }
    }
}

s7_test! {
    /// S3 request 10 on a bootstrapped fixture. Both containers, listed under the authority's
    /// prefix whole and one blob per page, give the same complete list, one GET per page. Every
    /// listed blob reads back with the listed length and ETag, and the authority record's ETag
    /// is the one `show` printed; a get over its cap fails, never truncating. A prefix with no
    /// blobs lists empty. A foreign container is refused with nothing journaled, and the view
    /// only ever sends GET.
    fn blob_reader_lists_and_gets_only_the_fixtures_own_containers() {
        run_case("blob-reader", |fixture| {
            let files = fixture.authority_files("reader")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let pair = fixture.containers().clone();
            let prefix = "s7/reader/";
            let start = fixture.blob().journal().len();
            let mut listings = Vec::new();
            for container in pair.names() {
                let whole = fixture.list_blobs(container, prefix)?;
                assert!(!whole.is_empty() && whole.iter().all(|item| item.name.starts_with(prefix)), "{container}: {whole:?}");
                let before = fixture.blob().journal().len();
                let paged = fixture.blobs().with_page_size(NonZeroU32::MIN).list(container, prefix)?;
                assert_eq!(paged, whole, "{container}: one blob per page lists the same");
                let pages = fixture.blob().journal()[before..].to_vec();
                assert_eq!(pages.len(), whole.len(), "{container}: one page per blob: {pages:?}");
                assert!(pages.iter().all(|line| line.contains("comp=list") && line.contains("maxresults=1")), "{pages:?}");
                assert!(!pages[0].contains("marker=") && pages[1..].iter().all(|line| line.contains("&marker=")), "{pages:?}");
                listings.push(whole);
            }
            let record = format!("{prefix}authority.json");
            let listed = listings[1].iter().find(|item| item.name == record).expect("the authority record in the coordination container").clone();
            assert_eq!(Some(&listed.etag), boot.recovering.etag.as_ref(), "the record's ETag is the one show printed");
            for (container, listing) in pair.names().into_iter().zip(&listings) {
                for item in listing {
                    let object = fixture.get_blob(container, &item.name)?;
                    assert_eq!((object.bytes.len() as u64, &object.etag), (item.length, &item.etag), "{container}/{}", item.name);
                }
            }
            let length = usize::try_from(listed.length).unwrap();
            let capped = fixture.blobs().with_max_blob(length - 1).get(pair.coord(), &record).unwrap_err();
            assert_eq!(capped.kind(), Kind::Containers, "{capped}");
            assert!(capped.message().contains(&format!("exceeds the {}-byte cap", length - 1)), "{capped}");
            assert_eq!(fixture.blobs().with_max_blob(length).get(pair.coord(), &record)?.bytes.len(), length);
            for container in pair.names() {
                assert_eq!(fixture.list_blobs(container, "s7/reader/none/")?, [], "{container}");
            }
            let sent = fixture.blob().journal()[start..].to_vec();
            assert!(sent.iter().all(|line| line.starts_with("GET /devstoreaccount1/dd009-")), "read-only: {sent:?}");
            let journal = fixture.blob().journal();
            for foreign in [format!("{}x", pair.data()), format!("dd009-{}-decoy", pair.id()), "devstoreaccount1".into(), String::new()] {
                for refused in [fixture.list_blobs(&foreign, prefix).unwrap_err(), fixture.get_blob(&foreign, &record).unwrap_err()] {
                    assert_eq!(refused.kind(), Kind::Fixture, "{foreign:?}: {refused}");
                    assert!(refused.message().contains("only its own two containers"), "{refused}");
                }
            }
            assert_eq!(fixture.blob().journal(), journal, "a refused call journals nothing");
            Ok(())
        });
    }
}

// S3 requests 3 and 4: parks of the monitor and the shutdown, decided from
// the journal alone, and archive triggers waited for until consumed.

/// A synthetic control journal line.
fn journal_line(event: &str, command: Value, detail: Value) -> JournalEvent {
    JournalEvent {
        event: event.into(),
        id: None,
        site: Value::Null,
        command,
        detail,
    }
}

/// A synthetic `park_point_entered` of `task`.
fn park_entered(task: &str) -> JournalEvent {
    journal_line("park_point_entered", json!({"task": task}), Value::Null)
}

/// A synthetic `park_point_completed` of `task`.
fn park_completed(task: &str, ok: bool) -> JournalEvent {
    journal_line(
        "park_point_completed",
        json!({"task": task}),
        json!({"ok": ok}),
    )
}

/// A synthetic successful `command_completed` of `op` for `task`.
fn task_done(op: &str, task: &str) -> JournalEvent {
    journal_line(
        "command_completed",
        json!({"op": op, "task": task}),
        json!({"ok": true, "result": null}),
    )
}

/// The index of the first event at `from` or later that matches `predicate`.
fn position(
    events: &[JournalEvent],
    from: usize,
    predicate: impl Fn(&JournalEvent) -> bool,
) -> usize {
    events
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, event)| predicate(event))
        .map(|(index, _)| index)
        .expect("the journal holds the event")
}

s7_test! {
    /// Request 3's decisions, on synthetic journals. S2d journals every line under the lock that
    /// guards its park flags, and sets a flag before it journals the park's completion: an entry
    /// after that completion waits, an entry before it is unsettled until an unpark, and anything
    /// out of turn is refused.
    fn park_states_are_decided_from_the_journal_alone() {
        use control::ParkTask::{Monitor, Shutdown};
        let park = || task_done("park", "monitor");
        let state = |events: &[JournalEvent], applied| control::park_state(events, Monitor, applied);
        // Never entered, or the last entry completed before or after the park: the next entry waits.
        assert_eq!(state(&[park()], 0), Ok(ParkState::Pending));
        assert_eq!(state(&[park_entered("monitor"), park_completed("monitor", true), park()], 2), Ok(ParkState::Pending));
        assert_eq!(state(&[park_entered("monitor"), park(), park_completed("monitor", true)], 1), Ok(ParkState::Pending));
        // An entry after the park's completion waits there.
        assert_eq!(state(&[park(), park_entered("monitor")], 0), Ok(ParkState::Parked(1)));
        assert_eq!(state(&[park_entered("monitor"), park(), park_completed("monitor", true), park_entered("monitor")], 1), Ok(ParkState::Parked(3)));
        // An entry before it, not completed, raced the park.
        assert_eq!(state(&[park_entered("monitor"), park()], 1), Ok(ParkState::Unsettled(0)));
        // The other task's lines and other events are not this task's.
        let received = journal_line("command_received", json!({"op": "park", "task": "monitor"}), Value::Null);
        let mixed = [park_entered("shutdown"), received, park(), park_entered("monitor")];
        assert_eq!(state(&mixed, 2), Ok(ParkState::Parked(3)));
        assert_eq!(control::park_state(&mixed, Shutdown, 2), Ok(ParkState::Unsettled(0)));
        let malformed = |event: &str, command: Value, detail: Value| vec![journal_line(event, command, detail), park()];
        for (events, applied, why) in [
            (vec![park(), park_entered("monitor"), park_completed("monitor", true)], 0, "the monitor passed its park point at journal event 2 while parked: it entered at 1, after the park at 0"),
            (vec![park_entered("monitor"), park_completed("monitor", false), park()], 2, "the monitor park point entered at journal event 0 failed at 1: the control failed"),
            (vec![park_entered("monitor"), park_entered("monitor"), park()], 2, "the monitor entered its park point again at journal event 1, without completing its entry at 0"),
            (vec![park_completed("monitor", true), park()], 1, "the monitor completed a park point at journal event 0 that it never entered"),
            (malformed("park_point_entered", json!({"task": "monitor", "extra": 1}), Value::Null), 1, "journal event 0 (park_point_entered) has a malformed command"),
            (malformed("park_point_entered", json!({"task": "reader"}), Value::Null), 1, "has a malformed command"),
            (malformed("park_point_completed", Value::Null, json!({"ok": true})), 1, "has a malformed command"),
            (malformed("park_point_entered", json!({"task": "monitor"}), json!({})), 1, "has a malformed detail"),
            (malformed("park_point_completed", json!({"task": "monitor"}), json!({"ok": "yes"})), 1, "has a malformed detail"),
            (malformed("park_point_completed", json!({"task": "monitor"}), json!({"ok": true, "extra": 1})), 1, "has a malformed detail"),
            (vec![park_entered("monitor"), park()], 0, "journal event 0 is park_point_entered, not a command_completed"),
            (vec![park()], 1, "journal event 1 is not in the journal (1 events)"),
        ] {
            let refused = state(&events, applied).unwrap_err();
            assert!(refused.contains(why), "{why}: {refused}");
        }
        // The shutdown passes its park point once: an entry before its park is found.
        let early = [park_entered("shutdown"), park_completed("shutdown", true), task_done("park", "shutdown")];
        assert_eq!(control::entered_before(&early, Shutdown, 2), Ok(Some(0)));
        assert_eq!(control::entered_before(&early, Shutdown, 0), Ok(None));
        assert_eq!(control::entered_before(&early, Monitor, 3), Ok(None));
        let refused = control::entered_before(&malformed("park_point_entered", json!({}), Value::Null), Shutdown, 2).unwrap_err();
        assert!(refused.contains("has a malformed command"), "{refused}");
        // An unsettled entry's completion, once journaled.
        let raced = [park_entered("monitor"), park(), task_done("unpark", "monitor"), park_entered("shutdown"), park_completed("shutdown", true), park_completed("monitor", true)];
        assert_eq!(control::entry_completed(&raced[..5], Monitor, 0), None);
        assert_eq!(control::entry_completed(&raced, Monitor, 0), Some(Ok(5)));
        let failed = control::entry_completed(&[park_entered("monitor"), park(), park_completed("monitor", false)], Monitor, 0);
        assert!(failed.unwrap().unwrap_err().contains("failed at 2: the control failed"));
    }
}

s7_test! {
    /// The rest of requests 3 and 4's journal reads, on synthetic journals: a task command's own
    /// completion at a cursor or later, two monitor completions as the proof of a whole recheck,
    /// and a trigger consumed at the attempt's site. A journal decision waits for its journal, ends
    /// at once when stderr closed without it, and is refused once the journal dropped an event.
    fn journal_reads_find_commands_rechecks_and_consumed_triggers() {
        let park = json!({"op": "park", "task": "monitor"});
        let refused = json!({"ok": false, "code": "not_started", "error": "go gate is not open"});
        let commands = [
            task_done("park", "monitor"),
            task_done("park", "shutdown"),
            journal_line("command_completed", park.clone(), refused),
            journal_line("command_received", park.clone(), Value::Null),
            task_done("unpark", "monitor"),
            task_done("park", "monitor"),
        ];
        assert_eq!(control::command_completed(&commands, 0, &park), Some((0, true)));
        assert_eq!(control::command_completed(&commands, 1, &park), Some((2, false)));
        assert_eq!(control::command_completed(&commands, 3, &park), Some((5, true)));
        assert_eq!(control::command_completed(&commands, 6, &park), None);
        assert_eq!(control::command_completed(&commands, 0, &json!({"op": "unpark", "task": "shutdown"})), None);
        // Two monitor completions at the cursor or later prove one whole recheck after it.
        let cycles = [
            park_entered("monitor"), park_completed("monitor", true), park_entered("shutdown"), park_entered("monitor"),
            park_completed("monitor", true), park_completed("shutdown", true), park_entered("monitor"), park_completed("monitor", true),
        ];
        assert_eq!(control::rechecked(&cycles, 0), Some(Ok(4)));
        assert_eq!(control::rechecked(&cycles, 1), Some(Ok(4)));
        assert_eq!(control::rechecked(&cycles, 2), Some(Ok(7)));
        assert_eq!(control::rechecked(&cycles[..7], 2), None, "the shutdown's completion is not the monitor's");
        assert_eq!(control::rechecked(&cycles, 5), None);
        let failed = control::rechecked(&[park_completed("monitor", true), park_completed("monitor", false)], 0);
        assert!(failed.unwrap().unwrap_err().contains("the monitor's park point failed at journal event 1"));
        let malformed = control::rechecked(&[journal_line("park_point_completed", json!({"task": "monitor"}), Value::Null)], 0);
        assert!(malformed.unwrap().unwrap_err().contains("has a malformed detail"));
        // A consumed trigger names the attempt's site.
        let site = ha_control::Site { tenant: "scope-1".into(), attempt: "ab".repeat(16), epoch: 2, request: None };
        let consumed = |site: &ha_control::Site| {
            let detail = json!({"tenant": site.tenant, "attempt": site.attempt, "epoch": site.epoch, "request": null});
            journal_line("archive_trigger_consumed", Value::Null, detail)
        };
        let other = ha_control::Site { epoch: 3, ..site.clone() };
        let triggers = [consumed(&site), task_done("park", "monitor"), consumed(&site), consumed(&other)];
        assert_eq!(control::trigger_consumed(&triggers, 0, &site), Some(Ok(0)));
        assert_eq!(control::trigger_consumed(&triggers, 1, &site), Some(Ok(2)));
        assert!(control::trigger_consumed(&triggers, 3, &site).unwrap().unwrap_err().contains("journal event 3 consumed an archive trigger at"));
        assert_eq!(control::trigger_consumed(&triggers, 4, &site), None);
        // A decision on the captured journal.
        let run = RunId::new("s7-decide-1").unwrap();
        let frame = |seq: u64, event: &str| Frame {
            stream: Stream::Stderr,
            seq,
            text: format!(
                r#"{{"command":null,"detail":null,"event":"{event}","id":null,"pid":4242,"run":"s7-decide-1","schema":"vlite.ha-control/1","site":null}}"#
            ),
            truncated: false,
            terminated: true,
        };
        let journal = Capture::new(Some(run.clone()), 4242, None);
        journal.observe(&frame(1, "control_bound"));
        assert_eq!(journal.journal_len(), 1);
        assert_eq!(journal.decide(Instant::now(), |events| (events.len() == 1).then_some("one")), Ok("one"));
        assert_eq!(journal.decide(Instant::now(), |events| (events.len() == 2).then_some("two")), Err(LogMiss::Deadline));
        journal.close();
        let started = Instant::now();
        assert_eq!(journal.decide(soon(30), |events| (events.len() == 2).then_some("two")), Err(LogMiss::Closed));
        assert!(started.elapsed() < Duration::from_secs(5), "a closed journal never waits out its deadline");
        let full = Capture::new(Some(run), 4242, None);
        for seq in 1..=(capture::MAX_EVENTS as u64) {
            full.observe(&frame(seq, "command_received"));
        }
        assert_eq!(full.decide(Instant::now(), |events| (events.len() == capture::MAX_EVENTS).then_some(())), Ok(()));
        full.observe(&frame(capture::MAX_EVENTS as u64 + 1, "command_completed"));
        let started = Instant::now();
        assert_eq!(full.decide(soon(30), |_| Some(())), Err(LogMiss::Incomplete), "no decision once the journal dropped an event");
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

/// Selects the scripted control child of
/// `parks_settle_a_raced_entry_and_a_lost_reply_through_the_journal`.
const SCRIPTED_CONTROL_VAR: &str = "VLITE_HA_S7_SCRIPTED_CONTROL";
const SCRIPTED_CONTROL_TEST: &str =
    "parks_settle_a_raced_entry_and_a_lost_reply_through_the_journal";

/// A journal line the scripted control writes: its event, command and detail.
type ScriptLine = (&'static str, Value, Value);

/// One command the scripted control expects: its op and task, the journal lines it writes
/// before and after the command's completion, the code it refuses with, if any, whether it
/// journals a refusal's completion (S2d always does; `false` scripts that contract broken), and
/// whether it replies at all.
struct ScriptStep {
    op: &'static str,
    task: Option<&'static str>,
    before: Vec<ScriptLine>,
    after: Vec<ScriptLine>,
    refusal: Option<&'static str>,
    completion: bool,
    reply: bool,
}

/// The scripted control child: it reads its capability, binds a loopback control port, prints
/// `CONTROL_READY`, and answers its script's commands in turn, journaling each command's lines
/// as S2d does, all before its reply. A command off the script is refused.
fn scripted_control() -> ! {
    let path = std::env::var_os(process::CONTROL_VAR).expect("the capability path");
    let capability: Value =
        serde_json::from_slice(&std::fs::read(path).expect("the capability")).expect("its JSON");
    let run = capability["run"].as_str().expect("its run").to_owned();
    let pid = std::process::id();
    let journal = |event: &str, id: Option<u64>, command: &Value, detail: &Value| {
        let line = json!({"schema": "vlite.ha-control/1", "event": event, "run": run, "pid": pid, "id": id, "site": null, "command": command, "detail": detail});
        eprintln!("{line}");
    };
    let entry = |task: &str| ("park_point_entered", json!({"task": task}), Value::Null);
    let completion = |task: &str| {
        (
            "park_point_completed",
            json!({"task": task}),
            json!({"ok": true}),
        )
    };
    let step = |op, task, before, after, refusal, reply| ScriptStep {
        op,
        task,
        before,
        after,
        refusal,
        completion: true,
        reply,
    };
    let script = vec![
        step("go", None, vec![], vec![], None, true),
        // A refused park, and one whose refusal's reply is lost.
        step(
            "park",
            Some("shutdown"),
            vec![],
            vec![],
            Some("not_started"),
            true,
        ),
        step(
            "park",
            Some("shutdown"),
            vec![],
            vec![],
            Some("not_started"),
            false,
        ),
        // A park that races the monitor's entry, and the unpark that settles it.
        step(
            "park",
            Some("monitor"),
            vec![entry("monitor")],
            vec![],
            None,
            true,
        ),
        step(
            "unpark",
            Some("monitor"),
            vec![],
            vec![completion("monitor")],
            None,
            true,
        ),
        step(
            "park",
            Some("monitor"),
            vec![],
            vec![entry("monitor")],
            None,
            true,
        ),
        // An unpark whose reply is lost.
        step(
            "unpark",
            Some("monitor"),
            vec![],
            vec![completion("monitor")],
            None,
            false,
        ),
        step(
            "park",
            Some("monitor"),
            vec![],
            vec![entry("monitor")],
            None,
            true,
        ),
        // A shutdown that entered its park point before its park.
        step(
            "park",
            Some("shutdown"),
            vec![entry("shutdown")],
            vec![],
            None,
            true,
        ),
        // A refused unpark whose completion is never journaled.
        ScriptStep {
            op: "unpark",
            task: Some("monitor"),
            before: vec![],
            after: vec![],
            refusal: Some("conflict"),
            completion: false,
            reply: true,
        },
    ];
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a loopback control port");
    let port = listener.local_addr().expect("its address").port();
    // A newline first: the test harness may have left a partial line.
    print!("\nCONTROL_READY {port}\n");
    std::io::stdout().flush().expect("stdout");
    let mut steps = script.into_iter();
    for stream in listener.incoming() {
        let mut stream = stream.expect("a control connection");
        let mut line = String::new();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(&stream), &mut line)
            .expect("a request line");
        let request: Value = serde_json::from_str(&line).expect("a JSON request");
        let id = request["id"].as_u64();
        let mut command = request.clone();
        for key in ["run", "token", "id"] {
            command.as_object_mut().expect("an object").remove(key);
        }
        journal("command_received", id, &command, &Value::Null);
        let next = steps
            .next()
            .filter(|step| request["op"] == step.op && request["task"].as_str() == step.task);
        let Some(step) = next else {
            journal(
                "command_completed",
                id,
                &command,
                &json!({"ok": false, "code": "off_script", "error": "off the script"}),
            );
            stream
                .write_all(b"ERR off_script \"off the script\"\n")
                .expect("the refusal");
            continue;
        };
        for (event, command, detail) in &step.before {
            journal(event, None, command, detail);
        }
        let reply = match step.refusal {
            None => {
                journal(
                    "command_completed",
                    id,
                    &command,
                    &json!({"ok": true, "result": null}),
                );
                "OK null\n".to_owned()
            }
            Some(code) => {
                if step.completion {
                    journal(
                        "command_completed",
                        id,
                        &command,
                        &json!({"ok": false, "code": code, "error": "refused"}),
                    );
                }
                format!("ERR {code} \"refused\"\n")
            }
        };
        for (event, command, detail) in &step.after {
            journal(event, None, command, detail);
        }
        if step.reply {
            stream.write_all(reply.as_bytes()).expect("the reply");
        }
    }
    panic!("the scripted control's listener closed");
}

s7_test! {
    /// Request 3's control side, against a scripted control child that journals each command as
    /// S2d does, so every case is exact. A refused park changes nothing, even when its reply is
    /// lost. A park that raced the monitor's entry is settled by an unpark, then sent again, and
    /// returns the entry after it. An unpark whose reply is lost is settled by its journaled
    /// completion. A shutdown that entered its park point before its park is not parked. A
    /// refusal returns only once its journaled completion is captured, and one whose completion
    /// never comes is a protocol failure. Parks still outstanding at finish kill the child. Local
    /// refusals send nothing.
    fn parks_settle_a_raced_entry_and_a_lost_reply_through_the_journal() {
        if std::env::var_os(SCRIPTED_CONTROL_VAR).is_some() {
            scripted_control();
        }
        let mut fixture = Fixture::with_options("scripted-parks", no_artifacts()).unwrap();
        let capability = fixture.capability("scripted").unwrap();
        let args = [SCRIPTED_CONTROL_TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"];
        let spec = WriterSpec::self_test_program(std::env::current_exe().unwrap(), args)
            .control(&capability)
            .with_env(SCRIPTED_CONTROL_VAR, "1");
        let mut child = fixture.spawn_writer("scripted", spec).unwrap();
        let mut control = child.wait_control(soon(30)).unwrap();
        let ledger = child.handle().ledger().expect("the child's ledger").clone();
        let local = |error: HarnessError, why: &str| {
            let message = error.message();
            assert!(error.kind() == Kind::Control && message.contains(why) && message.contains("nothing was sent"), "{why}: {error}");
        };
        local(control.park(ParkTask::Monitor, soon(10)).unwrap_err(), "park before go");
        control.go().unwrap();
        let refused = control.park(ParkTask::Shutdown, soon(10)).unwrap_err();
        assert_eq!((refused.kind(), refused.code()), (Kind::Control, Some("not_started")), "{refused}");
        assert!(ledger.outstanding().is_empty(), "a refusal changes nothing: {:?}", ledger.outstanding());
        let lost = control.park(ParkTask::Shutdown, soon(10)).unwrap_err();
        assert_eq!(lost.kind(), Kind::Control, "{lost}");
        assert!(lost.message().contains("refused park shutdown (journal event 5); its reply was lost"), "{lost}");
        assert!(ledger.outstanding().is_empty(), "a refusal settled by the journal changes nothing: {:?}", ledger.outstanding());
        local(control.unpark(ParkTask::Shutdown).unwrap_err(), "the shutdown is not parked");
        local(control.wait_parked(ParkTask::Shutdown, soon(10)).unwrap_err(), "the shutdown is not parked");
        // The park raced the monitor's entry: an unpark settles it, and the park is sent again.
        let parked = control.park(ParkTask::Monitor, soon(10)).unwrap();
        let names: Vec<String> = child.journal_events().into_iter().map(|event| event.event).collect();
        assert_eq!(
            names[6..15],
            [
                "command_received", "park_point_entered", "command_completed",
                "command_received", "command_completed", "park_point_completed",
                "command_received", "command_completed", "park_point_entered",
            ],
            "the raced park, the unpark, the entry's completion, and the park sent again: {names:?}"
        );
        assert_eq!(parked, Parked { task: ParkTask::Monitor, applied: 13, entered: Some(14) });
        assert_eq!(control.wait_parked(ParkTask::Monitor, soon(10)).unwrap(), 14);
        assert_eq!(ledger.outstanding(), ["monitor parked"]);
        local(control.park(ParkTask::Monitor, soon(10)).unwrap_err(), "the monitor is already parked");
        local(control.monitor_rechecked(control.journal_cursor(), soon(10)).unwrap_err(), "the monitor is parked");
        // A lost reply is settled by the journal.
        assert_eq!(control.unpark(ParkTask::Monitor).unwrap(), 16, "the unpark's journaled completion");
        assert!(ledger.outstanding().is_empty(), "{:?}", ledger.outstanding());
        assert_eq!(ledger.summary()["parks"], json!({"monitor": "unparked", "shutdown": null}));
        let parked = control.park(ParkTask::Monitor, soon(10)).unwrap();
        assert_eq!(parked, Parked { task: ParkTask::Monitor, applied: 19, entered: Some(20) });
        // A shutdown that entered its park point before its park is not parked.
        let late = control.park(ParkTask::Shutdown, soon(10)).unwrap_err();
        assert_eq!(late.kind(), Kind::Protocol, "{late}");
        assert!(late.message().contains("entered its park point at journal event 22, before the park at 23: it is not parked"), "{late}");
        assert_eq!(ledger.outstanding(), ["monitor parked", "shutdown parked"]);
        // A refusal returns only once its completion is captured, so it can never settle a later
        // command's lost reply. A refusal whose completion never comes is a protocol failure.
        let silent = control.unpark(ParkTask::Monitor).unwrap_err();
        assert_eq!(silent.kind(), Kind::Protocol, "{silent}");
        assert!(silent.message().contains("showed no command_completed for the refused unpark monitor: the deadline passed"), "{silent}");
        assert_eq!(ledger.outstanding(), ["monitor parked", "shutdown parked"], "a refusal changes nothing");
        assert!(child.journal_violations().is_empty(), "{:?}", child.journal_violations());
        let root = fixture.root().to_path_buf();
        let failed = fixture.finish().expect_err("outstanding parks fail finish");
        let why = "still had outstanding barriers or parks at finish, so it was killed: monitor parked, shutdown parked";
        assert!(failed.message().contains(why), "{failed}");
        let status = child.exit_status().unwrap().expect("finish reaped the child");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "killed, never terminated: {status:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

s7_test! {
    /// Request 3 against the real binary: a disposable A at E, serving, its monitor rechecking
    /// every 500 ms. Two monitor completions after a cursor prove a recheck. Parked, the monitor
    /// waits at an entry after its park; a transfer to E+1 then leaves A serving, and a recheck
    /// proof is refused. Unparked, the monitor completes that entry only after the unpark
    /// arrived, and its recheck fences A. The shutdown, parked earlier, then waits at its park
    /// point while A answers 503 `writer_authority_unavailable`, and A exits only once it is
    /// unparked.
    fn parks_hold_the_monitor_and_shutdown_until_unparked() {
        run_case("parks", |fixture| {
            let files = fixture.authority_files("parks")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let epoch = boot.epoch();
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("parks")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            control.continue_attempt()?;
            let port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            let cursor = control.journal_cursor();
            let proof = control.monitor_rechecked(cursor, soon(15))?;
            assert!(proof > cursor, "{proof} after {cursor}");
            // Parked, the monitor waits at an entry after the park's completion.
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            let entered = monitor.entered.expect("the monitor waits at its park point");
            assert!(entered > monitor.applied, "{monitor:?}");
            let events = a.journal_events();
            assert_eq!((events[monitor.applied].event.as_str(), &events[monitor.applied].command), ("command_completed", &json!({"op": "park", "task": "monitor"})));
            assert_eq!((events[entered].event.as_str(), &events[entered].command), ("park_point_entered", &json!({"task": "monitor"})));
            let refused = control.monitor_rechecked(control.journal_cursor(), soon(15)).expect_err("parked");
            assert!(refused.message().contains("the monitor is parked") && refused.message().contains("nothing was sent"), "{refused}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            // A transfer to E+1: the parked monitor cannot recheck, so A still serves.
            let current = fixture.show("show-serving", &files)?;
            let transfer = control.prepare_transfer(&current)?;
            let after = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &after), Ok(()));
            let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
            assert_eq!((ready.status, ready.header("x-vlite-epoch")), (200, Some(epoch.to_string().as_str())), "{ready:?}");
            let (logged, missed) = a.handle().capture().log_events();
            assert!(missed == 0 && !logged.iter().any(|event| event.event == "writer_fenced"), "no fence while the monitor is parked");
            // Unparked, the monitor completes its entry only after the unpark arrived, and its
            // recheck fences A.
            control.unpark(ParkTask::Monitor)?;
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?.fields;
            assert_eq!((fenced["local_epoch"].as_u64(), fenced["observed_epoch"].as_u64()), (Some(epoch), Some(epoch + 1)), "{fenced}");
            let events = a.journal_events();
            let unpark = position(&events, monitor.applied, |event| event.event == "command_received" && event.command == json!({"op": "unpark", "task": "monitor"}));
            let completion = position(&events, entered + 1, |event| event.event == "park_point_completed" && event.command == json!({"task": "monitor"}));
            assert!(unpark < completion, "the entry at {entered} completed at {completion}, before the unpark arrived at {unpark}");
            assert_eq!(events[completion].detail, json!({"ok": true}));
            // The fence stops A: its shutdown waits at its park point, and A answers meanwhile.
            let waiting = control.wait_parked(ParkTask::Shutdown, soon(15))?;
            assert!(waiting > shutdown.applied, "{waiting} after {shutdown:?}");
            let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
            assert_eq!((ready.status, ready.json()?["error"]["code"].as_str()), (503, Some("writer_authority_unavailable")), "{ready:?}");
            assert_eq!(a.exit_status()?, None, "A runs while its shutdown is parked");
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            // The reap does not wait for the stderr drain, which still holds A's last frames.
            assert!(a.handle().drains_done(soon(10)), "A's journal is complete");
            let events = a.journal_events();
            let unpark = position(&events, shutdown.applied, |event| event.event == "command_received" && event.command == json!({"op": "unpark", "task": "shutdown"}));
            let completion = position(&events, waiting + 1, |event| event.event == "park_point_completed" && event.command == json!({"task": "shutdown"}));
            assert!(unpark < completion, "the shutdown completed its park point at {completion}, before the unpark arrived at {unpark}");
            let ledger = a.handle().ledger().expect("A's control ledger").summary();
            assert_eq!(ledger["parks"], json!({"monitor": "unparked", "shutdown": "unparked"}));
            Ok(())
        });
    }
}

s7_test! {
    /// Request 4 against the real binary: A at E, serving, with a frame to archive and
    /// `after-upload-before-response@1` armed at its site. `archive_trigger` is refused before
    /// the announcement, with nothing sent; then it returns once the journal shows the trigger
    /// consumed at A's site, and the consumed trigger's cycle reaches the barrier. Released, the
    /// cycle ends, and a second trigger is consumed after the first: one consumption per trigger.
    fn archive_trigger_waits_for_its_consumption_at_the_attempt_site() {
        run_case("archive-trigger", |fixture| {
            let files = fixture.authority_files("trigger")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: boot.epoch() };
            let capability = fixture.capability("trigger")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            let early = control.archive_trigger(soon(10)).expect_err("before the announcement");
            assert!(early.message().contains("names the announced attempt") && early.message().contains("nothing was sent"), "{early}");
            let site = control.wait_attempt(&expected, soon(30))?;
            control.continue_attempt()?;
            let port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            let put = port.call(&RequestSpec::put_json("/v1/vectors/1", &json!({"vector": [1.0, 0.0, 0.0]})), soon(10))?;
            assert_eq!(put.status, 204, "{put:?}");
            let upload = control.arm(BarrierPoint::AfterUploadBeforeResponse, BarrierScope::Attempt, NonZeroU32::MIN)?;
            let consumed = control.archive_trigger(soon(30))?;
            let events = a.journal_events();
            assert_eq!(events[consumed].event, "archive_trigger_consumed");
            assert_eq!(events[consumed].detail, json!({"tenant": site.tenant, "attempt": site.attempt, "epoch": site.epoch, "request": null}));
            control.wait_arrival(&upload, soon(30))?;
            control.release(&upload, soon(30))?;
            let again = control.archive_trigger(soon(30))?;
            assert!(again > consumed, "{again} after {consumed}");
            let consumptions = a.journal_events().iter().filter(|event| event.event == "archive_trigger_consumed").count();
            assert_eq!(consumptions, 2, "one consumption per trigger");
            assert_eq!(a.handle().ledger().expect("A's control ledger").summary()["archive_triggers"], 2);
            Ok(())
        });
    }
}
/// A synthetic data-port answer.
fn synthetic_answer(status: u16, headers: &[(&str, &str)], body: &[u8]) -> HttpObservation {
    HttpObservation {
        status,
        headers: headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect(),
        body: body.to_vec(),
        request_id: "7-1".into(),
        counter: 1,
    }
}

/// A synthetic attempt at `epoch`, restored from `base`, with `outcome`.
fn synthetic_attempt(epoch: u64, base: &bootstrap::Head, outcome: AttemptOutcome) -> AttemptView {
    AttemptView {
        installation_id: "0123456789abcdef".into(),
        scope_id: "s7-succ".into(),
        lineage: "0123456789abcdef".into(),
        epoch,
        nonce: "n1".into(),
        base_set_id: base.set_id.clone(),
        base_epoch: base.epoch,
        base_sequence: base.sequence,
        outcome,
    }
}

/// A synthetic claim at `epoch`.
fn synthetic_claim(epoch: u64) -> AttemptClaim {
    AttemptClaim {
        claim_epoch: epoch,
        claim_revision: "f".repeat(32),
        writer_id_prefix: "0123456789ab".into(),
        claimed_unix_ms: 1,
    }
}

s7_test! {
    /// Request 13's oracles, on synthetic answers, records, tags, attempts and records of the
    /// authority: each passes exactly what rule 11 asks, and refuses every single deviation.
    fn successor_oracles_are_exact() {
        // Rule 2's answer: the status, the refusal's code or no error, and exactly one epoch.
        let refusal = br#"{"error":{"code":"not_found","message":"m"}}"#;
        assert_eq!(successor::check_answer("GET /ready", &synthetic_answer(200, &[("X-VLite-Epoch", "3")], b"{\"ready\":true}"), 200, None, 3), Ok(()));
        assert_eq!(successor::check_answer("GET", &synthetic_answer(404, &[("x-vlite-epoch", "3")], refusal), 404, Some("not_found"), 3), Ok(()));
        assert_eq!(successor::check_answer("PUT", &synthetic_answer(204, &[("x-vlite-epoch", "3")], b""), 204, None, 3), Ok(()));
        let deviations: Vec<(&str, HttpObservation, u16, Option<&str>)> = vec![
            ("another status", synthetic_answer(503, &[("x-vlite-epoch", "3")], b"{}"), 200, None),
            ("a success with an error body", synthetic_answer(200, &[("x-vlite-epoch", "3")], refusal), 200, None),
            ("another refusal code", synthetic_answer(404, &[("x-vlite-epoch", "3")], br#"{"error":{"code":"gone","message":"m"}}"#), 404, Some("not_found")),
            ("a refusal without an error body", synthetic_answer(404, &[("x-vlite-epoch", "3")], b"{}"), 404, Some("not_found")),
            ("no epoch", synthetic_answer(200, &[], b"{}"), 200, None),
            ("two epochs", synthetic_answer(200, &[("x-vlite-epoch", "3"), ("X-VLite-Epoch", "3")], b"{}"), 200, None),
            ("another epoch", synthetic_answer(200, &[("x-vlite-epoch", "2")], b"{}"), 200, None),
        ];
        for (why, answer, status, code) in deviations {
            let refused = successor::check_answer(why, &answer, status, code, 3).expect_err(why);
            assert!(refused.starts_with(why), "{refused}");
        }
        // A record read back: its ID, and its vector exactly, as f32 bits.
        let record = |id: &str, vector: &str| {
            synthetic_answer(200, &[], format!(r#"{{"id":"{id}","vector":{vector},"payload_base64":"","metadata":{{}}}}"#).as_bytes())
        };
        let vector = [0.1f32, -1.5, 3.0];
        assert_eq!(successor::check_record("GET", &record("7", "[0.1,-1.5,3.0]"), 7, &vector), Ok(()));
        let deviations = [
            ("another ID", record("8", "[0.1,-1.5,3.0]")),
            ("a numeric ID", synthetic_answer(200, &[], br#"{"id":7,"vector":[0.1,-1.5,3.0]}"#)),
            ("a shorter vector", record("7", "[0.1,-1.5]")),
            ("a longer vector", record("7", "[0.1,-1.5,3.0,0.0]")),
            ("one f32 step off", record("7", "[0.100000009,-1.5,3.0]")),
            ("a string element", record("7", r#"[0.1,"-1.5",3.0]"#)),
            ("not JSON", synthetic_answer(200, &[], b"<html>")),
        ];
        for (why, answer) in deviations {
            assert!(successor::check_record(why, &answer, 7, &vector).is_err(), "{why}");
        }
        // One strong ETag.
        let tagged = |tags: &[&str]| synthetic_answer(204, &tags.iter().map(|tag| ("ETag", *tag)).collect::<Vec<_>>(), b"");
        assert_eq!(successor::strong_etag("PUT", &tagged(&["\"r2-x\""])), Ok("\"r2-x\"".to_owned()));
        for tags in [&[][..], &["\"a\"", "\"a\""][..], &["W/\"a\""][..], &["a"][..], &["\"\""][..]] {
            assert!(successor::strong_etag("PUT", &tagged(tags)).is_err(), "{tags:?}");
        }
        // The designated record read back: its record, and the PUT's tag on the GET.
        let read = |tag: &str| {
            let mut answer = record("7", "[0.1,-1.5,3.0]");
            answer.headers.push(("ETag".into(), tag.into()));
            answer
        };
        assert_eq!(successor::check_read_back("GET", &tagged(&["\"t1\""]), &read("\"t1\""), 7, &vector), Ok(()));
        assert!(successor::check_read_back("GET", &tagged(&["\"t1\""]), &read("\"t2\""), 7, &vector).is_err(), "another tag");
        assert!(successor::check_read_back("GET", &tagged(&[]), &read("\"t1\""), 7, &vector).is_err(), "an untagged PUT");
        assert!(successor::check_read_back("GET", &tagged(&["\"t1\""]), &record("7", "[0.1,-1.5,3.0]"), 7, &vector).is_err(), "an untagged GET");
        assert!(successor::check_read_back("GET", &tagged(&["\"t1\""]), &read("\"t1\""), 8, &vector).is_err(), "another record");
        // R_B and no Q_B: one attempt, claimed at E+1, restored from X.
        let sha = |digit: char| digit.to_string().repeat(64);
        let x_json = json!({"epoch": 2, "set_id": "20261203T000000Z-0123456789abcdef", "manifest_sha256": sha('a'), "index_sha256": null, "sequence": 9, "chain_sha256": sha('c')});
        let x = bootstrap::Head::parse(&x_json).unwrap();
        let claimed = synthetic_attempt(3, &x, AttemptOutcome::Claimed(synthetic_claim(3)));
        assert_eq!(successor::check_attempt(std::slice::from_ref(&claimed), 3, &x), Ok(claimed.clone()));
        let restored = |set: &str, epoch: u64, sequence: u64| AttemptView { base_set_id: set.into(), base_epoch: epoch, base_sequence: sequence, ..claimed.clone() };
        let deviations: Vec<(&str, Vec<AttemptView>)> = vec![
            ("no attempt", vec![]),
            ("two attempts", vec![claimed.clone(), AttemptView { nonce: "n2".into(), ..claimed.clone() }]),
            ("claimed at another epoch", vec![AttemptView { outcome: AttemptOutcome::Claimed(synthetic_claim(2)), ..claimed.clone() }]),
            ("quarantined", vec![AttemptView { outcome: AttemptOutcome::Quarantined { reason: "r".into(), stage: "claimed".into(), claim: Some(synthetic_claim(3)), quarantined_unix_ms: 2 }, ..claimed.clone() }]),
            ("unresolved", vec![AttemptView { outcome: AttemptOutcome::Unresolved { stage: None }, ..claimed.clone() }]),
            ("another base set", vec![restored("20261203T000000Z-fedcba9876543210", 2, 9)]),
            ("another base epoch", vec![restored(&x.set_id, 1, 9)]),
            ("another base sequence", vec![restored(&x.set_id, 2, 8)]),
        ];
        for (why, attempts) in deviations {
            assert!(successor::check_attempt(&attempts, 3, &x).is_err(), "{why}");
        }
        // X: the record a transfer left, recovering, with no writer, naming a base.
        let transferred = AuthorityView::parse(&json!({
            "schema": bootstrap::RECORD_SCHEMA, "installation_id": "0123456789abcdef", "scope_id": "s7-succ",
            "lineage": "0123456789abcdef", "epoch": 3, "revision": "f".repeat(32), "phase": "recovering",
            "writer_present": false, "base": x_json, "head": null, "writer_profile": "disposable-v1", "etag": "\"0x3\"",
        }))
        .unwrap();
        assert_eq!(successor::successor_base(&transferred), Ok(x.clone()));
        let deviations = [
            ("serving", AuthorityView { phase: Phase::Serving, ..transferred.clone() }),
            ("a writer present", AuthorityView { writer_present: true, ..transferred.clone() }),
            ("no base", AuthorityView { base: None, ..transferred.clone() }),
        ];
        for (why, view) in deviations {
            assert!(successor::successor_base(&view).is_err(), "{why}");
        }
        // S_B: the same authority serving at E+1 with a writer, X still its base, and H_B at E+1.
        let h_b = bootstrap::Head::parse(&json!({"epoch": 3, "set_id": "20261203T000001Z-fedcba9876543210", "manifest_sha256": sha('b'), "index_sha256": null, "sequence": 9, "chain_sha256": sha('d')})).unwrap();
        let serving = AuthorityView { revision: "e".repeat(32), phase: Phase::Serving, writer_present: true, head: Some(h_b.clone()), etag: Some("\"0x4\"".into()), ..transferred.clone() };
        assert_eq!(successor::check_serving(&transferred, &serving), Ok(h_b.clone()));
        let deviations = [
            ("another installation", AuthorityView { installation_id: "fedcba9876543210".into(), ..serving.clone() }),
            ("another scope", AuthorityView { scope_id: "s7-other".into(), ..serving.clone() }),
            ("another lineage", AuthorityView { lineage: "fedcba9876543210".into(), ..serving.clone() }),
            ("another profile", AuthorityView { writer_profile: None, ..serving.clone() }),
            ("another epoch", AuthorityView { epoch: 4, ..serving.clone() }),
            ("still recovering", AuthorityView { phase: Phase::Recovering, ..serving.clone() }),
            ("no writer", AuthorityView { writer_present: false, ..serving.clone() }),
            ("another base", AuthorityView { base: Some(h_b.clone()), ..serving.clone() }),
            ("no base", AuthorityView { base: None, ..serving.clone() }),
            ("no head", AuthorityView { head: None, ..serving.clone() }),
            ("a head at the old epoch", AuthorityView { head: Some(bootstrap::Head { epoch: 2, ..h_b.clone() }), ..serving.clone() }),
        ];
        for (why, view) in deviations {
            assert!(successor::check_serving(&transferred, &view).is_err(), "{why}");
        }
    }
}

s7_test! {
    /// Request 13 against the real binary. A at E=2 publishes its initial base H_A, and its
    /// monitor is parked. A transfer to E=3 freezes X = H_A. B starts at E=3, with no control,
    /// on its own root `b/`, and reaches S_B(3,H_B;H_A), while A still serves at E=2. Unparked,
    /// A's monitor fences A, which exits 1 and leaves the record exactly S_B. A second start on
    /// B's root, and a start from a record with no base, are refused with nothing started.
    fn successor_starts_at_the_next_epoch_from_the_frozen_base() {
        run_case("successor", |fixture| {
            let files = fixture.authority_files("succ")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let epoch = boot.epoch();
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let capability = fixture.capability("succ")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            control.continue_attempt()?;
            let a_port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let served = fixture.show("show-served", &files)?;
            let h_a = served.head.clone().expect("A's initial base");
            assert_eq!((served.epoch, served.phase, h_a.epoch), (epoch, Phase::Serving, epoch));
            control.park(ParkTask::Monitor, soon(15))?;
            // Rule 6: A's park ends within the control timeout (30 s), so everything it waits
            // for, B's whole start included, stays inside 25 s of it.
            let unpark_by = Instant::now() + Duration::from_secs(25);
            let transfer = control.prepare_transfer(&served)?;
            let transferred = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&served, &transfer, &transferred), Ok(()));
            assert_eq!((transferred.epoch, transferred.base.as_ref()), (epoch + 1, Some(&h_a)));
            // A record with no base starts nothing.
            let bare = AuthorityView { base: None, ..transferred.clone() };
            let probes = SuccessorProbes { absent: 4_000_000_001, seeds: vec![], designated: 7, vector: vec![0.25, -1.5, 3.0] };
            let refused = fixture.start_successor("writer-b0", &files, "b", &bare, &probes, unpark_by).expect_err("no base");
            assert!(refused.kind() == Kind::Fixture && refused.message().contains("nothing was started"), "{refused}");
            assert!(!files.dir.join("b").exists(), "no root was created");
            // B's root is 1-8 of [a-z0-9], created new: anything else, A's existing `a/`
            // included, is refused, and creates nothing.
            let before = entry_names(&files.dir);
            for bad in ["a", "", "B", "b-1", "b.1", "123456789", "..", "b/c"] {
                let refused = files.writer_root(bad).expect_err(bad);
                assert_eq!(refused.kind(), Kind::Fixture, "{bad:?}: {refused}");
            }
            assert_eq!(entry_names(&files.dir), before, "a refused root creates nothing");
            let b = fixture.start_successor("writer-b", &files, "b", &transferred, &probes, unpark_by)?;
            assert_eq!((b.epoch, &b.base, &b.attempt.base_set_id), (epoch + 1, &h_a, &h_a.set_id));
            assert_eq!(b.files.image_root, files.dir.join("b").join("writer-images"));
            let mode = std::fs::symlink_metadata(files.dir.join("b")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
            // S_B(3,H_B;H_A): serving at E+1 with B's own head, H_A still the base.
            assert_eq!((b.record.epoch, b.record.phase, b.record.writer_present, b.record.base.as_ref()), (epoch + 1, Phase::Serving, true, Some(&h_a)));
            assert_eq!((b.record.head.as_ref(), b.head.epoch), (Some(&b.head), epoch + 1));
            assert!(b.head.set_id != h_a.set_id, "H_B is B's own head: {:?}", b.head);
            // B took its own root's generated capacity file (C2d).
            assert_eq!(fixture.generated_capacity(&b.files.image_root)?.path, files.dir.join("capacity-b.json"));
            // A still serves at E=2 while its monitor is parked.
            let ready = a_port.call(&RequestSpec::get("/ready"), unpark_by)?;
            assert_eq!(successor::check_answer("A's GET /ready", &ready, 200, None, epoch), Ok(()));
            assert!(Instant::now() < unpark_by, "B's start stayed inside the park's bound");
            // Unparked, A's monitor sees E+1 and fences A, which leaves the record exactly S_B.
            control.unpark(ParkTask::Monitor)?;
            let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?.fields;
            assert_eq!((fenced["local_epoch"].as_u64(), fenced["observed_epoch"].as_u64()), (Some(epoch), Some(epoch + 1)), "{fenced}");
            assert_eq!(a.wait_exit(soon(30))?.code(), Some(1));
            assert_eq!(fixture.show("show-after-a", &files)?, b.record, "the record stays exactly S_B");
            // B's root is created new: a second start on it starts nothing.
            let again = fixture.start_successor("writer-b2", &files, "b", &transferred, &probes, soon(10)).expect_err("B's root exists");
            assert_eq!(again.kind(), Kind::Fixture, "{again}");
            // B's start made exactly its four calls: /ready, the absent ID, the PUT and its GET.
            let ready = b.port.call(&RequestSpec::get("/ready"), soon(10))?;
            assert_eq!(successor::check_answer("B's GET /ready", &ready, 200, None, epoch + 1), Ok(()));
            assert_eq!(ready.counter, 5, "{ready:?}");
            Ok(())
        });
    }
}

s7_test! {
    /// Request 12. A private copy of H1's database serves a legacy writer on an existing file,
    /// with group commit, and the original stays byte for byte as H1 published it. The copy is
    /// created new and owner-only; a taken or bad name, a directory, a link or a missing source
    /// is refused, with nothing written. The writer passes no `--create-if-missing`, so a
    /// missing file refuses its start, and nothing creates it.
    fn a_private_copy_of_h1_serves_a_legacy_writer_that_never_creates() {
        run_case("private-copy", |fixture| {
            let files = fixture.authority_files("copy")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let original = boot.seed.database();
            let published = std::fs::read(&original).unwrap();
            let copy = fixture.private_copy(&original, "h1.vlite")?;
            let copies = fixture.root().join("copies");
            assert_eq!(copy, copies.join("h1.vlite"));
            assert_eq!(std::fs::read(&copy).unwrap(), published);
            let mode = |path: &Path| std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&copies), mode(&copy)), (0o700, 0o600));
            let link = fixture.root().join("h1-link");
            std::os::unix::fs::symlink(&original, &link).unwrap();
            let long = "a".repeat(65);
            let missing = copies.join("gone.vlite");
            // `/proc/self/mem` is a regular file whose read at offset 0 fails (EIO): a copy that
            // fails mid-way leaves nothing behind.
            let unreadable = Path::new("/proc/self/mem");
            let refusals = [
                (original.as_path(), "h1.vlite", "File exists"),
                (original.as_path(), "", "is not 1-64"),
                (original.as_path(), ".h1", "is not 1-64"),
                (original.as_path(), "-h1", "is not 1-64"),
                (original.as_path(), "H1.vlite", "is not 1-64"),
                (original.as_path(), "h1.Vlite", "is not 1-64"),
                (original.as_path(), "h1/x", "is not 1-64"),
                (original.as_path(), "..", "is not 1-64"),
                (original.as_path(), long.as_str(), "is not 1-64"),
                (files.dir.as_path(), "dir.vlite", "not a regular file"),
                (link.as_path(), "link.vlite", "not a regular file"),
                (missing.as_path(), "missing.vlite", "No such file"),
                (unreadable, "mem.vlite", "copy into"),
            ];
            for (source, name, why) in refusals {
                let refused = fixture.private_copy(source, name).expect_err(name);
                assert!(refused.kind() == Kind::Fixture && refused.message().contains(why), "{name:?}: {refused}");
            }
            assert_eq!(entry_names(&copies), ["h1.vlite"], "a refused copy writes nothing");
            assert_eq!(std::fs::read(&copy).unwrap(), published, "nor touches the taken one");
            assert!(fixture.private_copy(&original, &"a".repeat(64))?.is_file(), "64 bytes is a name");
            // A legacy writer on the existing copy, with group commit.
            let spec = WriterSpec::legacy_existing(&copy).group_commit(8, 0);
            let args: Vec<String> = spec.args().iter().map(|arg| arg.to_string_lossy().into_owned()).collect();
            assert_eq!(args[0], copy.to_string_lossy());
            assert!(!args.iter().any(|arg| arg == "--create-if-missing" || arg == "--create-format"), "{args:?}");
            let group = ["--group-commit", "--group-commit-requests", "8", "--group-commit-delay-ms", "0"];
            assert!(args.windows(5).any(|window| window == group), "{args:?}");
            for pair in [["--serve-mode", "writer"], ["--durability", "full"], ["--bind", "127.0.0.1:0"]] {
                assert!(args.windows(2).any(|window| window == pair), "{args:?}");
            }
            assert!(args.iter().any(|arg| arg == "--insecure-local"), "{args:?}");
            let mut writer = fixture.spawn_writer("legacy-copy", spec)?;
            let port = writer.wait_listening(soon(30))?;
            let body = json!({"vector": [0.5, 1.0, -2.0], "payload_base64": "AAAAAAAAAAA="});
            let put = port.call(&RequestSpec::put_json("/v1/vectors/1", &body), soon(10))?;
            assert_eq!(put.status, 204, "{put:?}");
            let get = port.call(&RequestSpec::get("/v1/vectors/1"), soon(10))?;
            assert_eq!((get.status, &get.json()?["vector"]), (200, &json!([0.5, 1.0, -2.0])), "{get:?}");
            let termination = writer.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert!(matches!(termination, Termination::AfterTerm(_)), "{termination:?}");
            assert!(std::fs::metadata(&copy).unwrap().len() > published.len() as u64, "the PUT grew the copy");
            assert_eq!(std::fs::read(&original).unwrap(), published, "H1's file is unchanged");
            // A missing database refuses the start, and nothing creates it.
            let absent = copies.join("absent.vlite");
            let refused = fixture.spawn_writer("legacy-absent", WriterSpec::legacy_existing(&absent))?;
            let status = refused.wait_exit(soon(30))?;
            assert!(!status.success() && !listening(&refused), "{status:?}");
            refused.wait_event(soon(10), "startup_or_shutdown_failure", |_| true)?;
            assert!(!absent.exists(), "the start created nothing");
            Ok(())
        });
    }
}

s7_test! {
    /// Request 9. A scratch copy of an attempt's database waits for every child this fixture
    /// started on the attempt's image root. While A runs, between two starts on its root that
    /// refused, the copy is refused; so is a root no child used. A view that is not one of the
    /// authority's attempts and a taken name are refused, with nothing copied. Once A has
    /// exited, a writer still running on no image root does not hold the copy back. The copy
    /// is `copies/<name>`, byte for byte A's file, and the library opens only the copy,
    /// read-only: A's two PUTs are its only commits after C0, each cut of its log holds every
    /// later commit, and reading changes no byte.
    fn scratch_copy_of_an_attempt_waits_for_every_writer_on_its_root() {
        run_case("scratch-copy", |fixture| {
            let files = fixture.authority_files("scratch")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, lineage) = (boot.epoch(), boot.lineage().to_owned());
            let copies = fixture.root().join("copies");
            // Starts on A's root that refuse at the precheck, before A and while it runs.
            let missing = files.dir.join("no-capacity.json");
            let refused_start = |fixture: &mut Fixture, label: &str| -> HarnessResult<()> {
                let start = fixture.spawn_writer(label, files.disposable().capacity_file(&missing))?;
                let status = start.wait_exit(soon(30))?;
                assert!(!status.success() && !listening(&start), "{label}: {status:?}");
                Ok(())
            };
            refused_start(fixture, "writer-early")?;
            assert!(!files.image_root.exists(), "a start refused at the precheck creates no root");
            let mut a = fixture.spawn_writer("writer-a", files.disposable())?;
            let port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let c0 = fixture.show("show-served", &files)?.head.expect("H_A").sequence;
            refused_start(fixture, "writer-late")?;
            let attempts = image_root::attempts(&files, &lineage, epoch)?;
            let [attempt] = attempts.as_slice() else { panic!("exactly A's attempt: {attempts:#?}") };
            assert!(matches!(attempt.outcome, AttemptOutcome::Claimed(_)), "R_A while A runs: {attempt:#?}");
            let running = fixture.attempt_copy(&files, attempt, "a.vlite").expect_err("A runs");
            assert!(running.kind() == Kind::Fixture && running.message().contains("still runs"), "{running}");
            assert!(!copies.exists(), "a refused copy creates nothing");
            // A's two PUTs, then A stops.
            for (id, vector) in [(1, [0.5, 1.0, -2.0]), (2, [1.5, -0.25, 4.0])] {
                let body = json!({"vector": vector, "payload_base64": "AAAAAAAAAAA="});
                let put = port.call(&RequestSpec::put_json(&format!("/v1/vectors/{id}"), &body), soon(10))?;
                assert_eq!(put.status, 204, "{put:?}");
            }
            let termination = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert!(matches!(termination, Termination::AfterTerm(_)), "{termination:?}");
            // A writer on no image root keeps running, and does not hold the copy back.
            let mut other = fixture.spawn_writer("writer-other", legacy(fixture, "other"))?;
            other.wait_listening(soon(30))?;
            // Views that are not one of the authority's attempts, and a root no child used.
            let unused = files.writer_root("z")?;
            let view = |change: &dyn Fn(&mut AttemptView)| {
                let mut view = attempt.clone();
                change(&mut view);
                view
            };
            let forged = [
                (view(&|view| view.scope_id = "s7-other".into()), &files, Kind::Fixture, "not of these files' authority"),
                (view(&|view| view.installation_id = "0123456789abcdef".into()), &files, Kind::Fixture, "not of these files' authority"),
                (view(&|view| view.nonce = format!("../{}", &view.nonce[3..])), &files, Kind::Fixture, "32 lowercase hex"),
                (view(&|view| view.nonce = format!("{}F", &view.nonce[..31])), &files, Kind::Fixture, "32 lowercase hex"),
                (view(&|view| view.nonce.truncate(31)), &files, Kind::Fixture, "32 lowercase hex"),
                (view(&|view| view.nonce.push('0')), &files, Kind::Fixture, "32 lowercase hex"),
                (view(&|view| view.nonce = "0".repeat(32)), &files, Kind::Protocol, "offline attempt reader refused"),
                (view(&|view| view.epoch += 1), &files, Kind::Protocol, "offline attempt reader refused"),
                (view(&|view| view.lineage = "0".repeat(16)), &files, Kind::Protocol, "offline attempt reader refused"),
                (attempt.clone(), &unused, Kind::Fixture, "no child of this fixture used"),
            ];
            for (forged, files, kind, why) in &forged {
                let refused = fixture.attempt_copy(files, forged, "forged.vlite").expect_err(why);
                assert!(refused.kind() == *kind && refused.message().contains(why), "{forged:?}: {refused}");
            }
            assert!(!copies.exists(), "a refused copy creates nothing");
            // The copy: A's file byte for byte, opened read-only.
            let scratch = fixture.attempt_copy(&files, attempt, "a.vlite")?;
            let (original, _) = image_root::attempt_database(&files, attempt)?;
            assert!(original.starts_with(&files.image_root) && original.ends_with("database.vlite"), "{original:?}");
            assert_eq!(scratch.path(), copies.join("a.vlite"));
            let bytes = std::fs::read(&original).unwrap();
            assert_eq!(std::fs::read(scratch.path()).unwrap(), bytes, "the copy is A's file");
            let mode = |path: &Path| std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&copies), mode(scratch.path())), (0o700, 0o600));
            assert!(scratch.database().is_read_only());
            assert_eq!(scratch.attempt(), attempt, "A's exit left its attempt as it was");
            // A's two PUTs are its only commits after C0, and every one is in the log's cut.
            assert_eq!(scratch.sequence()?, c0 + 2);
            assert_eq!((scratch.revision(1)?, scratch.revision(2)?), (Some(c0 + 1), Some(c0 + 2)));
            assert_eq!(scratch.record(1)?.map(|record| record.vector), Some(vec![0.5, 1.0, -2.0]));
            assert_eq!(scratch.record(2)?.map(|record| record.vector), Some(vec![1.5, -0.25, 4.0]));
            assert_eq!((scratch.record(3)?, scratch.revision(3)?), (None, None));
            let cut = |after: u64| -> HarnessResult<(u64, u64, u64, bool)> {
                let log = scratch.log_after(after)?;
                Ok((log.base_sequence, log.last_sequence, log.head_sequence, log.frames.is_empty()))
            };
            assert_eq!(cut(c0)?, (c0, c0 + 2, c0 + 2, false), "the log after C0");
            assert_eq!(cut(c0 + 1)?, (c0 + 1, c0 + 2, c0 + 2, false), "the log after C0+1");
            assert_eq!(cut(c0 + 2)?, (c0 + 2, c0 + 2, c0 + 2, true), "nothing after C0+2");
            // A taken name copies nothing more.
            let taken = fixture.attempt_copy(&files, attempt, "a.vlite").expect_err("taken");
            assert!(taken.kind() == Kind::Fixture && taken.message().contains("File exists"), "{taken}");
            assert_eq!(entry_names(&copies), ["a.vlite"]);
            drop(scratch);
            assert_eq!(std::fs::read(copies.join("a.vlite")).unwrap(), bytes, "reading changed no byte");
            assert_eq!(std::fs::read(&original).unwrap(), bytes, "and A's file is as A left it");
            other.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            Ok(())
        });
    }
}

s7_test! {
    /// Request 7 against the real binary. A's PUT, paused at `before-new-write-admission` on its
    /// own request ID, holds the data port until the barrier's arrival is shown for it. Then
    /// `GET /ready` and a `GET` of the PUT's ID pass beside it, with the IDs after its own, and
    /// the ID is still absent: the PUT is not admitted yet. Released, the PUT answers 204 with
    /// its own predicted ID, and the record is there.
    fn a_request_paused_at_its_barrier_lets_calls_pass_beside_it_and_keeps_its_id() {
        run_case("beside", |fixture| {
            let files = fixture.authority_files("beside")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: boot.epoch() };
            let capability = fixture.capability("beside")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            control.continue_attempt()?;
            let port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
            let id = port.next_request_id()?;
            let n: u64 = id.rsplit_once('-').and_then(|(_, counter)| counter.parse().ok()).expect("<pid>-<counter>");
            let armed = control.arm(BarrierPoint::BeforeNewWriteAdmission, BarrierScope::Request(id.clone()), NonZeroU32::MIN)?;
            let body = json!({"vector": [0.5, 1.0, -2.0], "payload_base64": "AAAAAAAAAAA="});
            let mut put = port.begin_call(&RequestSpec::put_json("/v1/vectors/1", &body), soon(60))?;
            assert_eq!(put.request_id(), id);
            let arrival = control.wait_arrival(&armed, soon(30))?;
            assert_eq!((arrival.pid(), arrival.barrier(), arrival.request()), (a.pid(), BarrierPoint::BeforeNewWriteAdmission, Some(id.as_str())));
            let busy = port.call(&RequestSpec::get("/ready"), soon(10)).expect_err("the PUT holds the port");
            assert!(busy.kind() == Kind::DataPort && busy.message().contains("is busy"), "{busy}");
            put.arrived(&arrival)?;
            let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
            assert_eq!((ready.status, ready.counter), (200, n + 1), "{ready:?}");
            let absent = port.call(&RequestSpec::get("/v1/vectors/1"), soon(10))?;
            assert_eq!((absent.status, absent.counter, error_code(&absent).as_deref()), (404, n + 2, Some("not_found")), "{absent:?}");
            control.release(&armed, soon(30))?;
            let answer = put.finish(soon(30))?;
            assert_eq!((answer.status, answer.request_id.as_str(), answer.counter), (204, id.as_str(), n), "{answer:?}");
            let got = port.call(&RequestSpec::get("/v1/vectors/1"), soon(10))?;
            assert_eq!((got.status, got.counter, &got.json()?["vector"]), (200, n + 3, &json!([0.5, 1.0, -2.0])), "{got:?}");
            assert_eq!(port.next_request_id()?, format!("{}-{}", a.pid(), n + 4));
            Ok(())
        });
    }
}

// Scenario rows (section 2). Each lands only once its D0-D8 dependencies
// have landed (decision 22(g)).

/// Whether `writer` printed a data listener.
fn listening(writer: &WriterProcess) -> bool {
    writer
        .ring()
        .frames
        .iter()
        .any(|frame| frame.stream == Stream::Stdout && frame.text.starts_with("LISTENING"))
}

s7_test! {
    /// R02, an already-claimed start: A holds the claim at E, parked before its first head,
    /// and B starts afterwards on the same authority and image root. B refuses
    /// `writer_authority_claimed` (409, no HTTP) before it allocates (decision 22(f)), so it
    /// leaves no intent, attempt or quarantine. A stays exactly C_A(E) until released, then
    /// S_A(E,H_A), with R_A and no Q_A. R02 has no D6 assertion.
    fn r02_an_already_claimed_start_is_refused_before_it_allocates() {
        run_case("r02", |fixture| {
            let files = fixture.authority_files("r02")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            // A, armed after wait-attempt and before continue, so @1 is the pre-bind claim.
            let capability_a = fixture.capability("r02-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability_a))?;
            let mut control_a = a.wait_control(soon(30))?;
            control_a.go()?;
            let site = control_a.wait_attempt(&expected, soon(30))?;
            let parked = control_a.arm(BarrierPoint::AfterClaimBeforeFirstHead, BarrierScope::Attempt, NonZeroU32::MIN)?;
            control_a.continue_attempt()?;
            control_a.wait_arrival(&parked, soon(30))?;
            // C_A(E): claimed before its first head, with no listener.
            let claimed = fixture.show("show-claimed", &files)?;
            let c_a = AuthorityView { writer_present: true, revision: claimed.revision.clone(), etag: claimed.etag.clone(), ..boot.recovering.clone() };
            assert_eq!(claimed, c_a, "C_A(E)");
            assert!(claimed.revision != boot.recovering.revision && claimed.etag != boot.recovering.etag, "the claim wrote the record");
            let claim = a.wait_event(soon(10), "writer_authority_claimed", |_| true)?.fields;
            assert_eq!((claim["epoch"].as_u64(), claim["attempt"].as_str()), (Some(epoch), Some(site.attempt.as_str())), "{claim}");
            let prefix = claim["writer_id_prefix"].as_str().filter(|prefix| prefix.len() == 8).expect("the claim's writer prefix");
            let attempts = image_root::attempts(&files, &lineage, epoch)?;
            let [attempt] = attempts.as_slice() else { panic!("exactly A's attempt: {attempts:#?}") };
            let AttemptOutcome::Claimed(receipt) = &attempt.outcome else { panic!("R_A and no Q_A: {attempt:#?}") };
            let r_a = AttemptView {
                installation_id: files.installation_id.clone(),
                scope_id: files.scope_id.clone(),
                lineage: lineage.clone(),
                epoch,
                nonce: site.attempt.clone(),
                base_set_id: h1.set_id.clone(),
                base_epoch: h1.epoch,
                base_sequence: h1.sequence,
                outcome: AttemptOutcome::Claimed(AttemptClaim {
                    claim_epoch: epoch,
                    claim_revision: claimed.revision.clone(),
                    writer_id_prefix: prefix.to_owned(),
                    claimed_unix_ms: receipt.claimed_unix_ms,
                }),
            };
            assert_eq!(attempt, &r_a, "R_A binds A's nonce, H1 and the claim");
            assert!(!listening(&a), "no listener before the first head");
            let tree = image_root::tree(&files.image_root)?;
            // B: the same authority and root, while A holds the claim.
            let capability_b = fixture.capability("r02-b")?;
            let mut b = fixture.spawn_writer("writer-b", files.disposable().control(&capability_b))?;
            let mut control_b = b.wait_control(soon(30))?;
            let refused = match control_b.go() {
                Ok(()) => control_b.wait_attempt(&expected, soon(30)).expect_err("B announces no attempt"),
                // B can refuse and exit before go's own reply is written.
                Err(error) => error,
            };
            assert_eq!(refusals::reported(&refused), WRITER_AUTHORITY_CLAIMED.expected(), "{refused}");
            assert_eq!(refused.pid(), Some(b.pid()));
            let status = b.exit_status()?.expect("the refusing B was reaped");
            assert_eq!(status.code(), Some(1), "{status:?}");
            let line = b.refusal().expect("B's refusal line");
            assert!(line.error.starts_with(&format!("{}: ", WRITER_AUTHORITY_CLAIMED.code)), "{line:?}");
            let events = b.journal_events();
            assert!(events.iter().any(|event| event.event == "go_gate" && event.detail == json!({"ok": true})));
            assert!(!events.iter().any(|event| matches!(event.event.as_str(), "attempt_announced" | "continue_gate" | "authority_attached")), "B refused before it announced");
            assert!(!listening(&b), "no HTTP from B");
            assert!(b.journal_violations().is_empty(), "{:?}", b.journal_violations());
            let logged: Vec<String> = b.events_after_exit()?.into_iter().map(|event| event.event).collect();
            assert!(!logged.iter().any(|event| event == "writer_authority_claimed"), "B never claimed: {logged:?}");
            // B changed nothing: the record and its ETag, the root's names and witnesses, the attempts.
            assert_eq!(fixture.show("show-refused", &files)?, c_a, "A is still exactly C_A(E)");
            assert_eq!(image_root::tree(&files.image_root)?, tree, "no B intent, attempt or quarantine");
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, attempts);
            assert!(!listening(&a));
            // Released, A binds, publishes its first head and confirms it: S_A(E,H_A).
            control_a.release(&parked, soon(30))?;
            let port = a.wait_listening(soon(30))?;
            let confirmed = a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?.fields;
            assert_eq!((confirmed["epoch"].as_u64(), confirmed["attempt_prefix"].as_str()), (Some(epoch), Some(&site.attempt[..8])), "{confirmed}");
            let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
            assert_eq!((ready.status, ready.header("x-vlite-epoch")), (200, Some(epoch.to_string().as_str())), "{ready:?}");
            let served = fixture.show("show-served", &files)?;
            let h_a = served.head.clone().expect("H_A");
            let s_a = AuthorityView { phase: Phase::Serving, head: Some(h_a.clone()), revision: served.revision.clone(), etag: served.etag.clone(), ..c_a.clone() };
            assert_eq!(served, s_a, "S_A(E,H_A) keeps H1 as its base");
            assert!(h_a.epoch == epoch && h_a.set_id != h1.set_id, "{h_a:?}");
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, attempts, "R_A and no Q_A");
            Ok(())
        });
    }
}

// R01 and R03: contenders prepared at a pre-claim park.

/// A disposable writer announced, armed and continued by [`prepare`]. Once its arrival at
/// `after-restore-before-claim@1` is shown, it is prepared: restored, and parked before its
/// claim.
struct Prepared {
    files: fixture::AuthorityFiles,
    writer: WriterProcess,
    control: Control,
    site: ha_control::Site,
    restored: control::ArmedBarrier,
    first_head: Option<control::ArmedBarrier>,
}

/// Starts a disposable writer of `files` with a control. After `wait-attempt` and before
/// `continue` it arms `after-restore-before-claim@1`, and for a contender that must park once
/// it has claimed, the pre-bind `after-claim-before-first-head@1` (decision 22(h)). Then it
/// continues the attempt.
fn prepare(
    fixture: &mut Fixture,
    label: &str,
    files: &fixture::AuthorityFiles,
    expected: &AttemptExpectation,
    first_head: bool,
) -> HarnessResult<Prepared> {
    let capability = fixture.capability(&format!("{}-{label}", fixture.case()))?;
    let mut writer = fixture.spawn_writer(
        &format!("writer-{label}"),
        files.disposable().control(&capability),
    )?;
    let mut control = writer.wait_control(soon(30))?;
    control.go()?;
    let site = control.wait_attempt(expected, soon(30))?;
    let restored = control.arm(
        BarrierPoint::AfterRestoreBeforeClaim,
        BarrierScope::Attempt,
        NonZeroU32::MIN,
    )?;
    let first_head = if first_head {
        Some(control.arm(
            BarrierPoint::AfterClaimBeforeFirstHead,
            BarrierScope::Attempt,
            NonZeroU32::MIN,
        )?)
    } else {
        None
    };
    control.continue_attempt()?;
    Ok(Prepared {
        files: files.clone(),
        writer,
        control,
        site,
        restored,
        first_head,
    })
}

/// The name of `leaf` among epoch `epoch`'s attempt objects in the authority store, under the
/// target's prefix (`image::coordination_name`): `claim.json` is a claim's published receipt.
fn attempt_object(files: &fixture::AuthorityFiles, epoch: u64, leaf: &str) -> String {
    let target: Value = serde_json::from_slice(&std::fs::read(&files.target).unwrap()).unwrap();
    let prefix = target["prefix"].as_str().expect("the target's prefix");
    format!("{prefix}writer-attempts/v1/e-{epoch:020}/{leaf}")
}

/// Epoch `epoch`'s attempt objects in the authority store, split into the rest (full names) and
/// its membership (decision 38: the names under `members/`, sorted). Every start registers its
/// member there before its reservation, and publishes its capacity record and central claim
/// request there just before its claim's compare-and-swap, so a receipt is only ever among the
/// rest.
fn epoch_objects(
    fixture: &Fixture,
    files: &fixture::AuthorityFiles,
    epoch: u64,
) -> HarnessResult<(Vec<String>, Vec<String>)> {
    let members = attempt_object(files, epoch, "members/");
    let (mut rest, mut names) = (Vec::new(), Vec::new());
    for item in fixture.list_blobs(
        fixture.containers().coord(),
        &attempt_object(files, epoch, ""),
    )? {
        match item.name.strip_prefix(&members) {
            Some(leaf) => names.push(leaf.to_owned()),
            None => rest.push(item.name),
        }
    }
    names.sort();
    Ok((rest, names))
}

/// An epoch's membership names: `count` members, the capacity records and central claim
/// requests of the nonces `requested` (decision 41 P2a: a start publishes its capacity record
/// just before its claim request), and the head.
fn membership_names(count: u64, requested: &[&str]) -> Vec<String> {
    let mut names: Vec<String> = (1..=count).map(|seq| format!("{seq:020}.json")).collect();
    for nonce in requested {
        names.push(format!("{nonce}.capacity.json"));
        names.push(format!("{nonce}.claim.json"));
    }
    names.push("head.json".to_owned());
    names.sort();
    names
}

/// R01, same-E contenders, with `winner` (0 for A, 1 for B) released first. A and B start at
/// E from the unclaimed R(E), each on its own image root, so the roots and nonces differ, and
/// each parks once restored, before its claim. Released first, the winner claims and parks
/// before its first head: C_W(E), with R_W and the one published claim receipt. Released
/// next, the loser's claim, prepared from the same unclaimed version, loses its
/// compare-and-swap: it refuses `writer_authority_conflict` (409), not
/// `writer_authority_claimed`, and is quarantined at `restored`, with no receipt, no claim and
/// no listener, while the record stays exactly C_W(E). Released, the winner serves
/// S_W(E,H_W;H1). D6, the loser's classification (quarantined at its own E, never eligible as a
/// retired epoch), is INCOMPLETE.
fn r01_same_e_contenders(case: &str, winner: usize) {
    run_case(case, |fixture| {
        let files = fixture.authority_files("r01")?;
        let boot = fixture.bootstrap("boot", &files)?;
        let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
        let expected = AttemptExpectation {
            tenant: files.scope_id.clone(),
            epoch,
        };
        let a = prepare(fixture, "a", &files, &expected, winner == 0)?;
        let b = prepare(
            fixture,
            "b",
            &files.writer_root("b")?,
            &expected,
            winner == 1,
        )?;
        for contender in [&a, &b] {
            contender
                .control
                .wait_arrival(&contender.restored, soon(60))?;
        }
        // Both prepared from the unclaimed record, and neither has changed it: R(E).
        assert_eq!(
            fixture.show("show-prepared", &files)?,
            boot.recovering,
            "R(E)"
        );
        let view = |contender: &Prepared, outcome: AttemptOutcome| AttemptView {
            installation_id: files.installation_id.clone(),
            scope_id: files.scope_id.clone(),
            lineage: lineage.clone(),
            epoch,
            nonce: contender.site.attempt.clone(),
            base_set_id: h1.set_id.clone(),
            base_epoch: h1.epoch,
            base_sequence: h1.sequence,
            outcome,
        };
        for contender in [&a, &b] {
            let restored = view(
                contender,
                AttemptOutcome::Unresolved {
                    stage: Some("restored".into()),
                },
            );
            assert_eq!(
                image_root::attempts(&contender.files, &lineage, epoch)?,
                [restored],
                "restored, unclaimed"
            );
            assert!(!listening(&contender.writer), "no listener before a claim");
        }
        assert!(
            a.site.attempt != b.site.attempt && a.files.image_root != b.files.image_root,
            "the nonces and roots differ"
        );
        // Each contender registered its member in E's membership before its reservation;
        // neither has published a claim request or a claim.
        assert_eq!(
            epoch_objects(fixture, &files, epoch)?,
            (vec![], membership_names(2, &[])),
            "no claim published yet"
        );
        let (mut w, mut l) = if winner == 0 { (a, b) } else { (b, a) };
        // The winner, released first, claims and parks before its first head: C_W(E).
        let parked = w
            .first_head
            .clone()
            .expect("the winner parks before its first head");
        w.control.release(&w.restored, soon(30))?;
        w.control.wait_arrival(&parked, soon(30))?;
        let claimed = fixture.show("show-claimed", &files)?;
        let c_w = AuthorityView {
            writer_present: true,
            revision: claimed.revision.clone(),
            etag: claimed.etag.clone(),
            ..boot.recovering.clone()
        };
        assert_eq!(claimed, c_w, "C_W(E)");
        assert!(
            claimed.revision != boot.recovering.revision && claimed.etag != boot.recovering.etag,
            "the claim wrote the record"
        );
        let claim = w
            .writer
            .wait_event(soon(10), "writer_authority_claimed", |_| true)?
            .fields;
        assert_eq!(
            (claim["epoch"].as_u64(), claim["attempt"].as_str()),
            (Some(epoch), Some(w.site.attempt.as_str())),
            "{claim}"
        );
        let prefix = claim["writer_id_prefix"]
            .as_str()
            .filter(|prefix| prefix.len() == 8)
            .expect("the claim's writer prefix");
        let attempts = image_root::attempts(&w.files, &lineage, epoch)?;
        let [attempt] = attempts.as_slice() else {
            panic!("exactly the winner's attempt: {attempts:#?}")
        };
        let AttemptOutcome::Claimed(receipt) = &attempt.outcome else {
            panic!("R_W: {attempt:#?}")
        };
        let r_w = view(
            &w,
            AttemptOutcome::Claimed(AttemptClaim {
                claim_epoch: epoch,
                claim_revision: claimed.revision.clone(),
                writer_id_prefix: prefix.to_owned(),
                claimed_unix_ms: receipt.claimed_unix_ms,
            }),
        );
        assert_eq!(
            attempt, &r_w,
            "R_W binds the winner's nonce, H1 and the claim"
        );
        // The one claim receipt published is exactly the winner's `receipt.json`.
        let claim_name = attempt_object(&files, epoch, "claim.json");
        // Beside it, E's membership holds the winner's central claim request.
        assert_eq!(
            epoch_objects(fixture, &files, epoch)?,
            (
                vec![claim_name.clone()],
                membership_names(2, &[w.site.attempt.as_str()])
            ),
            "one claim receipt"
        );
        let (database, _) = image_root::attempt_database(&w.files, attempt)?;
        let receipt_bytes = std::fs::read(database.with_file_name("receipt.json")).unwrap();
        assert_eq!(
            fixture
                .get_blob(fixture.containers().coord(), &claim_name)?
                .bytes,
            receipt_bytes,
            "the winner's receipt"
        );
        assert!(!listening(&w.writer), "no listener before the first head");
        // The loser's claim, prepared from the same unclaimed version, loses its compare-and-swap.
        match l.control.release(&l.restored, soon(30)) {
            Ok(()) => {}
            // The loser can refuse and exit before release's own reply is written.
            Err(error) => assert_eq!(
                refusals::reported(&error),
                WRITER_AUTHORITY_CONFLICT.expected(),
                "{error}"
            ),
        }
        let status = l.writer.wait_exit(soon(30))?;
        assert_eq!(status.code(), Some(1), "{status:?}");
        let logged: Vec<String> = l
            .writer
            .events_after_exit()?
            .into_iter()
            .map(|event| event.event)
            .collect();
        assert!(
            !logged
                .iter()
                .any(|event| event == "writer_authority_claimed"),
            "the loser never claimed: {logged:?}"
        );
        let line = l.writer.refusal().expect("the loser's refusal line");
        let refused = (line.code.as_deref(), line.status);
        assert_eq!(
            refused,
            (
                Some(WRITER_AUTHORITY_CONFLICT.code),
                Some(WRITER_AUTHORITY_CONFLICT.status)
            ),
            "not claimed: {line:?}"
        );
        assert!(!listening(&l.writer), "no HTTP from the loser");
        assert!(
            l.writer.journal_violations().is_empty(),
            "{:?}",
            l.writer.journal_violations()
        );
        let attempts = image_root::attempts(&l.files, &lineage, epoch)?;
        let [attempt] = attempts.as_slice() else {
            panic!("exactly the loser's attempt: {attempts:#?}")
        };
        let AttemptOutcome::Quarantined {
            quarantined_unix_ms,
            ..
        } = &attempt.outcome
        else {
            panic!("Q_L: {attempt:#?}")
        };
        let q_l = view(
            &l,
            AttemptOutcome::Quarantined {
                reason: WRITER_AUTHORITY_CONFLICT.code.into(),
                stage: "restored".into(),
                claim: None,
                quarantined_unix_ms: *quarantined_unix_ms,
            },
        );
        assert_eq!(
            attempt, &q_l,
            "Q_L(writer_authority_conflict, restored), with no receipt"
        );
        assert_eq!(
            fixture.show("show-lost", &files)?,
            c_w,
            "the record is still exactly C_W(E)"
        );
        // The loser's central claim request was published before its compare-and-swap lost.
        let requested = [w.site.attempt.as_str(), l.site.attempt.as_str()];
        assert_eq!(
            epoch_objects(fixture, &files, epoch)?,
            (vec![claim_name], membership_names(2, &requested)),
            "still one claim receipt"
        );
        // Released, the winner binds, publishes its first head and confirms it: S_W(E,H_W;H1).
        w.control.release(&parked, soon(30))?;
        let port = w.writer.wait_listening(soon(30))?;
        let confirmed = w
            .writer
            .wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?
            .fields;
        assert_eq!(
            (
                confirmed["epoch"].as_u64(),
                confirmed["attempt_prefix"].as_str()
            ),
            (Some(epoch), Some(&w.site.attempt[..8])),
            "{confirmed}"
        );
        let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
        assert_eq!(
            (ready.status, ready.header("x-vlite-epoch")),
            (200, Some(epoch.to_string().as_str())),
            "{ready:?}"
        );
        let served = fixture.show("show-served", &files)?;
        let h_w = served.head.clone().expect("H_W");
        let s_w = AuthorityView {
            phase: Phase::Serving,
            head: Some(h_w.clone()),
            revision: served.revision.clone(),
            etag: served.etag.clone(),
            ..c_w.clone()
        };
        assert_eq!(served, s_w, "S_W(E,H_W) keeps H1 as its base");
        assert!(h_w.epoch == epoch && h_w.set_id != h1.set_id, "{h_w:?}");
        assert_eq!(
            image_root::attempts(&w.files, &lineage, epoch)?,
            [r_w],
            "R_W"
        );
        assert_eq!(
            image_root::attempts(&l.files, &lineage, epoch)?,
            [q_l],
            "Q_L"
        );
        Ok(())
    });
}

s7_test! {
    /// R01 with A released first: A claims, and B's prepared claim loses.
    fn r01_same_e_contenders_a_released_first() {
        r01_same_e_contenders("r01-a", 0);
    }
}

s7_test! {
    /// R01 again, on a fresh fixture with the release order reversed: B claims, and A's
    /// prepared claim loses.
    fn r01_same_e_contenders_b_released_first() {
        r01_same_e_contenders("r01-b", 1);
    }
}

s7_test! {
    /// R03, a second transfer against a prepared successor. A starts at E from R(E) and parks
    /// once restored, before its claim, and a transfer from A's control host takes the record
    /// to E+1. B starts at E+1 from that record, on its own root, and parks the same way; a
    /// second transfer, from B's control host while B is prepared, takes the record to E+2.
    /// Each host transfers once, and A's consumed transfer is never retried. Released, both
    /// stale claims lose their compare-and-swap: each refuses `writer_authority_conflict` (409)
    /// and is quarantined at `restored`, with no receipt, no claim and no HTTP. The record ends
    /// exactly (E+2, Recovering, head null, base H1, no writer). D6, that neither attempt is
    /// ever resumed or resurrected, is INCOMPLETE.
    fn r03_a_second_transfer_refuses_both_prepared_claims() {
        run_case("r03", |fixture| {
            let files = fixture.authority_files("r03")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, h1, lineage) = (boot.epoch(), boot.base().clone(), boot.lineage().to_owned());
            let at = |epoch| AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            let transferred = |record: &AuthorityView, epoch| {
                assert_eq!((record.epoch, record.phase, record.base.as_ref(), record.head.as_ref(), record.writer_present), (epoch, Phase::Recovering, Some(&h1), None, false), "{record:?}");
            };
            // A, prepared at E; the first transfer, from A's host: T(H1) at E+1.
            let mut a = prepare(fixture, "a", &files, &at(epoch), false)?;
            a.control.wait_arrival(&a.restored, soon(60))?;
            let prepared = fixture.show("show-prepared", &files)?;
            assert_eq!(prepared, boot.recovering, "R(E)");
            let transfer = a.control.prepare_transfer(&prepared)?;
            let t1 = fixture.show("show-first", &files)?;
            assert_eq!(bootstrap::check_transferred(&prepared, &transfer, &t1), Ok(()));
            transferred(&t1, epoch + 1);
            let again = a.control.prepare_transfer(&t1).expect_err("one transfer per host");
            assert!(again.message().contains("one-shot") && again.message().contains("nothing was sent"), "{again}");
            // B, prepared at E+1 from that record; the second transfer, from B's host while B is
            // prepared: E+2, with H1 still the base.
            let mut b = prepare(fixture, "b", &files.writer_root("b")?, &at(epoch + 1), false)?;
            b.control.wait_arrival(&b.restored, soon(60))?;
            assert_eq!(fixture.show("show-successor", &files)?, t1, "B's preparation changed nothing");
            let transfer = b.control.prepare_transfer(&t1)?;
            let t2 = fixture.show("show-second", &files)?;
            assert_eq!(bootstrap::check_transferred(&t1, &transfer, &t2), Ok(()));
            transferred(&t2, epoch + 2);
            let view = |contender: &Prepared, epoch, outcome| AttemptView {
                installation_id: files.installation_id.clone(),
                scope_id: files.scope_id.clone(),
                lineage: lineage.clone(),
                epoch,
                nonce: contender.site.attempt.clone(),
                base_set_id: h1.set_id.clone(),
                base_epoch: h1.epoch,
                base_sequence: h1.sequence,
                outcome,
            };
            for (contender, epoch) in [(&a, epoch), (&b, epoch + 1)] {
                let restored = view(contender, epoch, AttemptOutcome::Unresolved { stage: Some("restored".into()) });
                assert_eq!(image_root::attempts(&contender.files, &lineage, epoch)?, [restored], "restored, unclaimed");
                assert!(!listening(&contender.writer), "no listener before a claim");
            }
            // Released, both stale claims lose their compare-and-swap.
            for (contender, epoch) in [(&mut a, epoch), (&mut b, epoch + 1)] {
                match contender.control.release(&contender.restored, soon(30)) {
                    Ok(()) => {}
                    // A stale claim can refuse and exit before release's own reply is written.
                    Err(error) => assert_eq!(refusals::reported(&error), WRITER_AUTHORITY_CONFLICT.expected(), "{error}"),
                }
                let status = contender.writer.wait_exit(soon(30))?;
                assert_eq!(status.code(), Some(1), "{status:?}");
                let logged: Vec<String> = contender.writer.events_after_exit()?.into_iter().map(|event| event.event).collect();
                assert!(!logged.iter().any(|event| event == "writer_authority_claimed"), "no claim: {logged:?}");
                let line = contender.writer.refusal().expect("the refusal line");
                let refused = (line.code.as_deref(), line.status);
                assert_eq!(refused, (Some(WRITER_AUTHORITY_CONFLICT.code), Some(WRITER_AUTHORITY_CONFLICT.status)), "{line:?}");
                assert!(!listening(&contender.writer), "no HTTP");
                assert!(contender.writer.journal_violations().is_empty(), "{:?}", contender.writer.journal_violations());
                let attempts = image_root::attempts(&contender.files, &lineage, epoch)?;
                let [attempt] = attempts.as_slice() else { panic!("exactly one attempt: {attempts:#?}") };
                let AttemptOutcome::Quarantined { quarantined_unix_ms, .. } = &attempt.outcome else { panic!("Q(restored): {attempt:#?}") };
                let outcome = AttemptOutcome::Quarantined {
                    reason: WRITER_AUTHORITY_CONFLICT.code.into(),
                    stage: "restored".into(),
                    claim: None,
                    quarantined_unix_ms: *quarantined_unix_ms,
                };
                assert_eq!(attempt, &view(contender, epoch, outcome), "Q(writer_authority_conflict, restored), with no receipt");
                // Its member and its central claim request, published before its compare-and-swap lost.
                assert_eq!(epoch_objects(fixture, &files, epoch)?, (vec![], membership_names(1, &[contender.site.attempt.as_str()])), "no claim receipt at E={epoch}");
            }
            // Neither stale claim changed the record: exactly (E+2, Recovering, head null, base H1).
            assert_eq!(fixture.show("show-final", &files)?, t2, "the second transfer's record");
            assert_eq!(fixture.list_blobs(fixture.containers().coord(), &attempt_object(&files, epoch + 2, ""))?, [], "no claim at E+2");
            Ok(())
        });
    }
}

// N01: a fixture-induced collision at a fresh start's own nonce.

/// Every regular file under `dir`, by its path relative to `dir`, with the SHA-256 of its exact
/// bytes. With `image_root::tree`, which keeps every name and each witness's bytes, it shows
/// which bytes under a root changed. A link or a special file fails it.
fn file_digests(dir: &Path) -> BTreeMap<PathBuf, String> {
    let mut digests = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        for entry in std::fs::read_dir(dir.join(&relative)).unwrap() {
            let name = relative.join(entry.unwrap().file_name());
            let meta = std::fs::symlink_metadata(dir.join(&name)).unwrap();
            if meta.is_dir() {
                pending.push(name);
            } else {
                assert!(
                    meta.is_file(),
                    "{} is a link or a special file",
                    name.display()
                );
                let digest = sha256_of(&std::fs::read(dir.join(&name)).unwrap());
                digests.insert(name, digest);
            }
        }
    }
    digests
}

/// The names in `before` and `after` that differ, sorted, each "added", "removed" or "changed".
fn changes<T: PartialEq>(
    before: &BTreeMap<PathBuf, T>,
    after: &BTreeMap<PathBuf, T>,
) -> Vec<(PathBuf, &'static str)> {
    let mut changes: Vec<(PathBuf, &'static str)> = after
        .iter()
        .filter_map(|(name, entry)| match before.get(name) {
            None => Some((name.clone(), "added")),
            Some(old) if old != entry => Some((name.clone(), "changed")),
            Some(_) => None,
        })
        .collect();
    changes.extend(
        before
            .keys()
            .filter(|name| !after.contains_key(*name))
            .map(|name| (name.clone(), "removed")),
    );
    changes.sort();
    changes
}

/// N01's collision fixture: A's retained attempt, its intent and its whole attempt directory,
/// copied to `to`'s names in the same epoch directory `epoch_dir`. A's nonce `from` is replaced
/// by `to` in every JSON witness, and every other file is copied byte for byte. Each entry keeps
/// its source's mode, and none is created over an existing name.
fn occupy(epoch_dir: &Path, from: &str, to: &str) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let copy = |source: &Path, target: &Path| {
        let mut bytes = std::fs::read(source).unwrap();
        if source
            .extension()
            .is_some_and(|extension| extension == "json")
        {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replace(from, to)
                .into_bytes();
        }
        let mode = std::fs::metadata(source).unwrap().permissions().mode() & 0o777;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(target)
            .unwrap();
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .unwrap();
    };
    let intents = epoch_dir.join("intents");
    copy(
        &intents.join(format!("a-{from}.json")),
        &intents.join(format!("a-{to}.json")),
    );
    let source = epoch_dir.join(format!("a-{from}"));
    let target = epoch_dir.join(format!("a-{to}"));
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let mode = std::fs::metadata(source.join(&relative))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        std::fs::DirBuilder::new()
            .mode(mode)
            .create(target.join(&relative))
            .unwrap();
        for entry in std::fs::read_dir(source.join(&relative)).unwrap() {
            let name = relative.join(entry.unwrap().file_name());
            let meta = std::fs::symlink_metadata(source.join(&name)).unwrap();
            if meta.is_dir() {
                pending.push(name);
            } else {
                assert!(
                    meta.is_file(),
                    "{} is a link or a special file",
                    name.display()
                );
                copy(&source.join(&name), &target.join(&name));
            }
        }
    }
}

s7_test! {
    /// N01, a fixture-induced collision at a fresh start's own nonce (review G6). A is prepared
    /// at E from R(E) and killed by its pid while parked before its claim, so its first
    /// allocation is retained at `restored`, with no receipt and no Q. B starts at the same E
    /// on the same root. Once B is announced, and before it continues, the harness occupies B's
    /// nonce, its intent and its attempt directory, with a strict copy of A's retained attempt,
    /// which the server's own offline reader reads as an attempt of B's nonce. Continued, B
    /// registers its attempt in the epoch's history (C2c) and its member in the epoch's
    /// membership in the authority store (decision 38), and then refuses its create-new
    /// intent: `writer_image_attempt_exists` (409), exit 1, no HTTP. Under the root only that
    /// registration and the capacity ledger, whose reservation B released, change: the occupied
    /// attempt, A's attempt and every other byte are kept, and no Q is written. The record stays
    /// exactly R(E). The collision is fixture-induced, not two natural draws of one nonce. D6:
    /// B's registration is asserted as no-resume history; S6's classification of the duplicate
    /// is INCOMPLETE.
    fn n01_an_occupied_attempt_is_refused_and_kept() {
        run_case("n01", |fixture| {
            let files = fixture.authority_files("n01")?;
            let boot = fixture.bootstrap("boot", &files)?;
            let (epoch, lineage) = (boot.epoch(), boot.lineage().to_owned());
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            // A's first allocation, retained: A is prepared, then killed by its pid.
            let a = prepare(fixture, "a", &files, &expected, false)?;
            a.control.wait_arrival(&a.restored, soon(60))?;
            let killed = a.writer.kill(Duration::from_secs(10))?;
            assert!(matches!(killed, Termination::AfterKill(status) if status.signal() == Some(9)), "{}", killed.describe());
            let attempts = image_root::attempts(&files, &lineage, epoch)?;
            let [retained] = attempts.as_slice() else { panic!("A's attempt: {attempts:#?}") };
            let restored = AttemptOutcome::Unresolved { stage: Some("restored".into()) };
            assert_eq!((retained.nonce.as_str(), &retained.outcome), (a.site.attempt.as_str(), &restored), "A, restored and unclaimed");
            // B, announced at the same E on the same root.
            let capability = fixture.capability(&format!("{}-b", fixture.case()))?;
            let mut writer = fixture.spawn_writer("writer-b", files.disposable().control(&capability))?;
            let mut control = writer.wait_control(soon(30))?;
            control.go()?;
            let site = control.wait_attempt(&expected, soon(30))?;
            assert_ne!(site.attempt, a.site.attempt, "a fresh nonce");
            // The collision fixture: a strict attempt of B's nonce.
            let (database, _) = image_root::attempt_database(&files, retained)?;
            let epoch_dir = database.parent().and_then(Path::parent).expect("the epoch directory").to_owned();
            occupy(&epoch_dir, &a.site.attempt, &site.attempt);
            let occupied = AttemptView { nonce: site.attempt.clone(), ..retained.clone() };
            let mut kept = vec![retained.clone(), occupied];
            kept.sort_by(|x, y| x.nonce.cmp(&y.nonce));
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, kept, "the reader reads the copy as an attempt of B's nonce");
            let (tree, digests) = (image_root::tree(&files.image_root)?, file_digests(&files.image_root));
            let ledger_path = files.image_root.join("capacity-v1/ledger.json");
            let ledger: Value = serde_json::from_slice(&std::fs::read(&ledger_path).unwrap()).unwrap();
            assert_eq!(fixture.show("show-occupied", &files)?, boot.recovering, "R(E)");
            // Continued, B refuses its create-new intent.
            match control.continue_attempt() {
                Ok(()) => {}
                // B can refuse and exit before continue's own reply is written.
                Err(error) => assert_eq!(refusals::reported(&error), WRITER_IMAGE_ATTEMPT_EXISTS.expected(), "{error}"),
            }
            let status = writer.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let logged: Vec<String> = writer.events_after_exit()?.into_iter().map(|event| event.event).collect();
            for event in ["writer_image_restored", "writer_authority_claimed", "writer_image_quarantined"] {
                assert!(!logged.iter().any(|logged| logged == event), "{event}: {logged:?}");
            }
            let line = writer.refusal().expect("B's refusal line");
            assert_eq!((line.code.as_deref(), line.status), (Some(WRITER_IMAGE_ATTEMPT_EXISTS.code), Some(WRITER_IMAGE_ATTEMPT_EXISTS.status)), "{line:?}");
            assert!(line.error.contains("the attempt's intent already exists"), "the create-new intent collides: {line:?}");
            assert!(!listening(&writer), "no HTTP");
            assert!(writer.journal_violations().is_empty(), "{:?}", writer.journal_violations());
            // Under the root, only B's registration and the ledger changed.
            let relative = epoch_dir.strip_prefix(&files.image_root).unwrap().to_owned();
            let registered = relative.join("history").join(format!("{}.json", site.attempt));
            let mut expected_changes = vec![(PathBuf::from("capacity-v1/ledger.json"), "changed"), (registered.clone(), "added")];
            expected_changes.sort();
            assert_eq!(changes(&tree, &image_root::tree(&files.image_root)?), expected_changes, "the names and witnesses");
            assert_eq!(changes(&digests, &file_digests(&files.image_root)), expected_changes, "the bytes");
            // The ledger: B's reservation and its one release moved only its revision.
            let released: Value = serde_json::from_slice(&std::fs::read(&ledger_path).unwrap()).unwrap();
            let without_revision = |ledger: &Value| {
                let mut ledger = ledger.clone();
                ledger.as_object_mut().expect("the ledger").remove("revision");
                ledger
            };
            assert_eq!(released["revision"].as_u64(), ledger["revision"].as_u64().map(|revision| revision + 2), "{ledger} {released}");
            assert_eq!(without_revision(&released), without_revision(&ledger), "the reservation released, nothing else");
            // D6, asserted: B's registration is no-resume history for B's nonce.
            let read = |path: &Path| -> Value { serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap() };
            let registration = read(&files.image_root.join(&registered));
            let intent = read(&epoch_dir.join("intents").join(format!("a-{}.json", site.attempt)));
            let volume = read(&files.image_root.join("capacity-v1/volume.json"));
            assert_eq!(registration["schema"], "vlite.writer-image-history/1");
            assert_eq!(registration["operation_id"], format!("start-{}", site.attempt));
            assert_eq!(registration["child"], format!("a-{}", site.attempt));
            assert_eq!(registration["attempt"], intent["attempt"], "B registered exactly the attempt the occupied intent names");
            assert_eq!(registration["volume"], volume["volume"]);
            assert_eq!(registration["process"]["kind"], "linux");
            assert_eq!(registration["process"]["pid"], writer.pid());
            let boot_id = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
            assert_eq!(registration["process"]["boot_id"], boot_id.trim());
            assert_eq!(registration["binary_sha256"], capacity::binary_sha256(Path::new(env!("CARGO_BIN_EXE_vlite-server")))?);
            assert!(!epoch_dir.join("history").join(format!("{}.claim.json", site.attempt)).exists(), "no claim request");
            // Kept: both attempts as they were, the record exactly R(E), and no claim receipt.
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, kept, "no Q, no adoption");
            assert_eq!(fixture.show("show-refused", &files)?, boot.recovering, "R(E)");
            // E's membership: A's member and B's, each registered before its reservation, and no claim request.
            assert_eq!(epoch_objects(fixture, &files, epoch)?, (vec![], membership_names(2, &[])), "no claim receipt");
            Ok(())
        });
    }
}

// The E=3 seeded base (ruling (b)): its checks, and the seeding against the real binary.

s7_test! {
    /// Ruling (b)'s seeding checks, on synthetic values. H_seed is in the seeding writer's own
    /// set and names an index, kept at `<prefix>sets/<set>/objects/<index_sha256>`. The index's
    /// bytes hash to that digest, and it lists exactly one checkpoint per seed record, each the
    /// seeding writer's at H_seed's epoch, contiguous from the baseline to H_seed's sequence
    /// and chain. Each single-field mismatch is refused, with its reason.
    fn seeding_checks_refuse_any_single_field_mismatch() {
        let sha = |digit: char| digit.to_string().repeat(64);
        let set = "20261204T000000Z-fedcba9876543210";
        let h1 = bootstrap::Head { epoch: 1, set_id: "20261203T000000Z-0123456789abcdef".into(), manifest_sha256: sha('a'), index_sha256: None, sequence: 0, chain_sha256: sha('c') };
        let authority = json!({"writer_id": "1".repeat(32), "epoch": 2, "scope_id": "s7-scope", "lineage": "0123456789abcdef"});
        let checkpoint = |from: u64, to: u64, chain: char| {
            json!({
                "schema": seeding::HA_CHECKPOINT_SCHEMA, "authority": authority,
                "checkpoint": {"sequence": to, "base_sequence": from, "segment_sha256": sha('d'), "segment_bytes": 96,
                    "bundle_sha256": sha('e'), "bundle_bytes": 512, "chain_sha256": sha(chain), "captured_unix_ms": 1_000 + to},
            })
        };
        let index = json!({
            "schema": seeding::HA_INDEX_SCHEMA, "authority": authority, "prior_head_sha256": sha('f'),
            "prior_head": {"epoch": 2, "set_id": set, "manifest_sha256": sha('5'), "index_sha256": sha('6'), "sequence": 4, "chain_sha256": sha('1')},
            "set_id": set, "installation_id": "0123456789abcdef", "header_sha256": sha('b'),
            "baseline_sequence": 3, "baseline_sha256": sha('9'), "checkpoints": [checkpoint(3, 4, '1'), checkpoint(4, 5, '2')],
        });
        // H_seed naming an index's exact bytes.
        let head_of = |index: &Value| {
            let bytes = serde_json::to_vec(index).unwrap();
            let head = bootstrap::Head { epoch: 2, set_id: set.into(), manifest_sha256: sha('5'), index_sha256: Some(capacity::sha256_hex(&bytes)), sequence: 5, chain_sha256: sha('2') };
            (head, bytes)
        };
        let (h_seed, bytes) = head_of(&index);
        let digest = h_seed.index_sha256.clone().unwrap();
        let key = seeding::index_key("s7/seeded/", &h_seed).expect("H_seed's index key");
        assert_eq!(key, format!("s7/seeded/sets/{set}/objects/{digest}"));
        assert_eq!(seeding::check_seed_head(&h1, &h_seed), Ok(()));
        let span = |from, to, chain| seeding::IndexCheckpoint { base_sequence: from, sequence: to, chain_sha256: sha(chain) };
        let read = seeding::SeedIndex { key: key.clone(), sha256: digest, baseline_sequence: 3, checkpoints: vec![span(3, 4, '1'), span(4, 5, '2')] };
        assert_eq!(seeding::check_seed_index(&h_seed, &key, &bytes, 2), Ok(read));
        // H_seed in H1's set, or naming no index, is refused.
        let in_h1 = bootstrap::Head { set_id: h1.set_id.clone(), ..h_seed.clone() };
        assert!(seeding::check_seed_head(&h1, &in_h1).unwrap_err().contains("in H1's set"));
        let unindexed = bootstrap::Head { index_sha256: None, ..h_seed.clone() };
        assert!(seeding::check_seed_head(&h1, &unindexed).unwrap_err().contains("names no archive index"));
        assert_eq!(seeding::index_key("s7/seeded/", &unindexed), None);
        assert!(seeding::check_seed_index(&unindexed, &key, &bytes, 2).unwrap_err().contains("names no archive index"));
        // Other bytes than the ones H_seed names, and another count of records.
        let mut flipped = bytes.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(seeding::check_seed_index(&h_seed, &key, &flipped, 2).unwrap_err().contains("do not hash"));
        for records in [1, 3] {
            let error = seeding::check_seed_index(&h_seed, &key, &bytes, records).unwrap_err();
            assert!(error.contains(&format!("lists 2 checkpoints, not {records}")), "{error}");
        }
        // Each single-field change of the index, with H_seed naming the changed bytes.
        type Change<'a> = Box<dyn Fn(&mut Value) + 'a>;
        let cases: Vec<(&str, Change<'_>, &str)> = vec![
            ("the legacy schema", Box::new(|index| index["schema"] = json!("vlite.cloud-backup-archive/1")), "the index's schema is"),
            ("another set", Box::new(|index| index["set_id"] = json!("20261204T000000Z-0000000000000000")), "of the set"),
            ("no baseline", Box::new(|index| { index.as_object_mut().unwrap().remove("baseline_sequence"); }), "no baseline sequence"),
            ("no list", Box::new(|index| index["checkpoints"] = json!({})), "lists no checkpoints"),
            ("one checkpoint fewer", Box::new(|index| { index["checkpoints"].as_array_mut().unwrap().pop(); }), "lists 1 checkpoints, not 2"),
            ("a checkpoint's schema", Box::new(|index| index["checkpoints"][0]["schema"] = json!(seeding::HA_INDEX_SCHEMA)), "checkpoint 0's schema"),
            ("another epoch's checkpoint", Box::new(|index| index["checkpoints"][1]["authority"]["epoch"] = json!(3)), "checkpoint 1 was archived at 3"),
            ("an empty span", Box::new(|index| index["checkpoints"][0]["checkpoint"]["sequence"] = json!(3)), "checkpoint 0 spans 3 to 3"),
            ("an overlap", Box::new(|index| index["checkpoints"][1]["checkpoint"]["base_sequence"] = json!(3)), "checkpoint 1 spans 3 to 5, not from 4"),
            ("no chain", Box::new(|index| { index["checkpoints"][1]["checkpoint"].as_object_mut().unwrap().remove("chain_sha256"); }), "checkpoint 1 names no sequences or chain"),
            ("another chain", Box::new(|index| index["checkpoints"][1]["checkpoint"]["chain_sha256"] = json!(sha('7'))), "not at H_seed's sequence 5"),
        ];
        for (why, change, expected) in cases {
            let mut changed = index.clone();
            change(&mut changed);
            let (head, bytes) = head_of(&changed);
            let error = seeding::check_seed_index(&head, &key, &bytes, 2).expect_err(why);
            assert!(error.contains(expected), "{why}: {error}");
        }
        // H_seed's own sequence or chain moved past the index.
        for (why, head) in [("a later sequence", bootstrap::Head { sequence: 6, ..h_seed.clone() }), ("another chain", bootstrap::Head { chain_sha256: sha('7'), ..h_seed.clone() })] {
            let error = seeding::check_seed_index(&head, &key, &bytes, 2).expect_err(why);
            assert!(error.contains("not at H_seed's sequence"), "{why}: {error}");
        }
    }
}

s7_test! {
    /// Ruling (b)'s seeding against the real binary, and its three pins. (1) H_seed's index is
    /// present: the one object at the key its head names in the data container, whose bytes
    /// hash to the head's digest. (2) It lists two checkpoints, one per seed record, each one
    /// commit, from the baseline to H_seed. (3) The transfer froze the base at H_seed: R(3), at
    /// E=3, recovering, with no head and no writer. A writer at 3 then restores H_seed: it
    /// parks at its second replay frame (`during-restore-replay@2`) and, released, claims at 3
    /// and serves both seed records.
    fn seeded_bootstrap_freezes_two_archived_checkpoints_as_the_base() {
        run_case("seeded", |fixture| {
            let files = fixture.authority_files("seeded")?;
            let seeded = fixture.bootstrap_seeded("boot", &files, soon(120))?;
            let h1 = seeded.bootstrap.base().clone();
            let h_seed = seeded.serving.head.clone().expect("H_seed");
            // 1. Present: the one object at its key, hashing to H_seed's digest.
            let listed: Vec<String> = fixture.list_blobs(fixture.containers().data(), &seeded.index.key)?.into_iter().map(|item| item.name).collect();
            assert_eq!(listed, std::slice::from_ref(&seeded.index.key));
            assert_eq!(Some(&seeded.index.sha256), h_seed.index_sha256.as_ref());
            // 2. Two checkpoints, one per seed record, each one commit.
            let base = seeded.index.baseline_sequence;
            let spans: Vec<(u64, u64)> = seeded.index.checkpoints.iter().map(|checkpoint| (checkpoint.base_sequence, checkpoint.sequence)).collect();
            assert_eq!(spans, [(base, base + 1), (base + 1, base + 2)]);
            assert_eq!((h_seed.epoch, h_seed.sequence, seeded.serving.base.as_ref()), (2, base + 2, Some(&h1)));
            // 3. R(3), with H_seed frozen as the base.
            let recovering = &seeded.recovering;
            assert_eq!((seeded.epoch(), recovering.phase, recovering.writer_present, recovering.head.as_ref()), (3, Phase::Recovering, false, None));
            assert_eq!(seeded.base(), &h_seed);
            // The seeded base replays: A at 3 parks at its second replay frame.
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch: 3 };
            let capability = fixture.capability("seeded-a")?;
            let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
            let mut control = a.wait_control(soon(30))?;
            control.go()?;
            control.wait_attempt(&expected, soon(30))?;
            let second = control.arm(BarrierPoint::DuringRestoreReplay, BarrierScope::Attempt, NonZeroU32::new(2).unwrap())?;
            control.continue_attempt()?;
            control.wait_arrival(&second, soon(30))?;
            control.release(&second, soon(30))?;
            // Released, A claims at 3 and serves both seed records.
            let port = a.wait_listening(soon(30))?;
            a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
            for (id, vector) in Seeded::records() {
                let path = format!("/v1/vectors/{id}");
                let get = port.call(&RequestSpec::get(&path), soon(10))?;
                let what = format!("GET {path}");
                assert_eq!(successor::check_answer(&what, &get, 200, None, 3).and_then(|()| successor::check_record(&what, &get, id, &vector)), Ok(()));
            }
            let attempts = image_root::attempts(&files, seeded.lineage(), 3)?;
            assert_eq!(successor::check_attempt(&attempts, 3, &h_seed).map(|attempt| attempt.base_sequence), Ok(h_seed.sequence));
            Ok(())
        });
    }
}

// B03, C01 and B11: an attempt that never claims, then B.

s7_test! {
    /// B03, a restored attempt loses its claim to a transfer, on the seeded base (ruling (b)),
    /// so H1 reads as H_seed. A starts at E=3 from R(3) and parks once restored, before its
    /// claim (`after-restore-before-claim@1`). A transfer from A's control host, conditioned on
    /// the `show` just before it, takes the record to T(H_seed) at E+1. Released, A's claim,
    /// prepared from R(E), loses its compare-and-swap: A refuses `writer_authority_conflict`
    /// (409) in its structured startup error, never an HTTP reply, exits 1 with no listener and
    /// no claim, and is quarantined at `restored`, with no receipt. The record stays exactly
    /// T(H_seed) until B starts at E+1 on its own root and reaches S_B(E+1, H_B; H_seed), with
    /// R_B and no Q_B, and reads both seed records (rule 11), and Q_A stays as it was. D6, S6's
    /// classification of A's attempt, is INCOMPLETE.
    fn b03_a_transfer_refuses_a_restored_claim() {
        run_case("b03", |fixture| {
            let files = fixture.authority_files("b03")?;
            let seeded = fixture.bootstrap_seeded("boot", &files, soon(120))?;
            let (epoch, base, lineage) = (seeded.epoch(), seeded.base().clone(), seeded.lineage().to_owned());
            let expected = AttemptExpectation { tenant: files.scope_id.clone(), epoch };
            // A, prepared at E: restored, and parked before its claim.
            let mut a = prepare(fixture, "a", &files, &expected, false)?;
            a.control.wait_arrival(&a.restored, soon(60))?;
            let nonce = a.site.attempt.clone();
            let view = |outcome| AttemptView {
                installation_id: files.installation_id.clone(),
                scope_id: files.scope_id.clone(),
                lineage: lineage.clone(),
                epoch,
                nonce: nonce.clone(),
                base_set_id: base.set_id.clone(),
                base_epoch: base.epoch,
                base_sequence: base.sequence,
                outcome,
            };
            let unclaimed = view(AttemptOutcome::Unresolved { stage: Some("restored".into()) });
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, [unclaimed], "I_A and its restored witness, unclaimed");
            assert!(!listening(&a.writer), "no listener before a claim");
            // The transfer, from A's control host: exactly T(H_seed) at E+1.
            let prepared = fixture.show("show-prepared", &files)?;
            assert_eq!(prepared, seeded.recovering, "R(E)");
            let transfer = a.control.prepare_transfer(&prepared)?;
            let t = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&prepared, &transfer, &t), Ok(()));
            assert_eq!((t.epoch, t.phase, t.base.as_ref(), t.head.as_ref(), t.writer_present), (epoch + 1, Phase::Recovering, Some(&base), None, false), "T(H_seed): {t:?}");
            // Released, A's claim, prepared from R(E), loses its compare-and-swap.
            match a.control.release(&a.restored, soon(30)) {
                Ok(()) => {}
                // A can refuse and exit before release's own reply is written.
                Err(error) => assert_eq!(refusals::reported(&error), WRITER_AUTHORITY_CONFLICT.expected(), "{error}"),
            }
            let status = a.writer.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let logged: Vec<String> = a.writer.events_after_exit()?.into_iter().map(|event| event.event).collect();
            assert!(!logged.iter().any(|event| event == "writer_authority_claimed"), "no claim: {logged:?}");
            let line = a.writer.refusal().expect("A's structured startup error");
            assert_eq!((line.code.as_deref(), line.status), (Some(WRITER_AUTHORITY_CONFLICT.code), Some(WRITER_AUTHORITY_CONFLICT.status)), "{line:?}");
            assert!(!listening(&a.writer), "no HTTP");
            assert!(a.writer.journal_violations().is_empty(), "{:?}", a.writer.journal_violations());
            let attempts = image_root::attempts(&files, &lineage, epoch)?;
            let [attempt] = attempts.as_slice() else { panic!("A's attempt: {attempts:#?}") };
            let AttemptOutcome::Quarantined { quarantined_unix_ms, .. } = &attempt.outcome else { panic!("Q_A: {attempt:#?}") };
            let q_a = view(AttemptOutcome::Quarantined { reason: WRITER_AUTHORITY_CONFLICT.code.into(), stage: "restored".into(), claim: None, quarantined_unix_ms: *quarantined_unix_ms });
            assert_eq!(attempt, &q_a, "Q_A(writer_authority_conflict, restored), with no receipt");
            // At E, A's member and its central claim request, published before its
            // compare-and-swap lost; at E+1, nothing before B starts.
            assert_eq!(epoch_objects(fixture, &files, epoch)?, (vec![], membership_names(1, &[nonce.as_str()])), "no claim receipt at E={epoch}");
            assert_eq!(fixture.list_blobs(fixture.containers().coord(), &attempt_object(&files, epoch + 1, ""))?, [], "nothing at E+1 before B");
            // Before B, exactly T(H_seed).
            assert_eq!(fixture.show("show-before-b", &files)?, t, "exactly T(H_seed)");
            // B at E+1, on its own root: S_B(E+1, H_B; H_seed), with R_B and no Q_B, serving
            // both seed records with their exact vectors.
            let probes = SuccessorProbes { absent: 4_000_000_001, seeds: Seeded::records(), designated: 7, vector: vec![0.25, -1.5, 3.0] };
            let b = fixture.start_successor("writer-b", &files, "b", &t, &probes, soon(60))?;
            assert_eq!((b.epoch, &b.base, b.head.epoch), (epoch + 1, &base, epoch + 1));
            assert!(b.head.set_id != base.set_id, "H_B is B's own head: {:?}", b.head);
            // After B, exactly S_B, and Q_A as it was.
            assert_eq!(fixture.show("show-after-b", &files)?, b.record, "S_B(E+1, H_B; H_seed)");
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, [q_a], "Q_A, kept");
            Ok(())
        });
    }
}

/// Where C01 and B11 kill A.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Crash {
    /// C01: once restored, parked before its claim (`after-restore-before-claim@1`).
    Restored,
    /// B11: mid-restore, parked at its second replayed frame (`during-restore-replay@2`).
    Replaying,
}

/// C01 and B11, on the seeded base (ruling (b)) at E=3. A starts from R(3), parks at
/// `crash`'s barrier and is killed there by its pid. B then starts at 3 on the same root,
/// with a fresh nonce, and reaches S_B(3, H_B; H_seed), while A's retained attempt stays byte
/// for byte as the kill left it.
fn killed_then_fresh(case: &str, crash: Crash) {
    run_case(case, |fixture| {
        let files = fixture.authority_files(case)?;
        let seeded = fixture.bootstrap_seeded("boot", &files, soon(120))?;
        let (epoch, h_seed, lineage) = (
            seeded.epoch(),
            seeded.base().clone(),
            seeded.lineage().to_owned(),
        );
        let expected = AttemptExpectation {
            tenant: files.scope_id.clone(),
            epoch,
        };
        let identity = [
            files.installation_id.as_str(),
            files.scope_id.as_str(),
            lineage.as_str(),
        ]
        .join("\0");
        let epoch_dir = files
            .image_root
            .join(sha256_of(identity.as_bytes()))
            .join(format!("e-{epoch:020}"));
        let ledger_path = files.image_root.join("capacity-v1/ledger.json");
        let read = |path: &Path| -> Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        let digest = |path: &Path| sha256_of(&std::fs::read(path).unwrap());
        // A, parked at the crash's barrier and killed there by its pid.
        let capability = fixture.capability(&format!("{case}-a"))?;
        let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
        let mut control = a.wait_control(soon(30))?;
        control.go()?;
        let site = control.wait_attempt(&expected, soon(30))?;
        let (point, occurrence, stage) = match crash {
            Crash::Restored => (BarrierPoint::AfterRestoreBeforeClaim, 1, "restored"),
            Crash::Replaying => (BarrierPoint::DuringRestoreReplay, 2, "intent"),
        };
        let parked = control.arm(
            point,
            BarrierScope::Attempt,
            NonZeroU32::new(occurrence).unwrap(),
        )?;
        control.continue_attempt()?;
        control.wait_arrival(&parked, soon(60))?;
        let killed = a.kill(Duration::from_secs(10))?;
        assert!(
            matches!(killed, Termination::AfterKill(status) if status.signal() == Some(9)),
            "{}",
            killed.describe()
        );
        assert!(!listening(&a), "no HTTP");
        let logged: Vec<String> = a
            .events_after_exit()?
            .into_iter()
            .map(|event| event.event)
            .collect();
        assert!(
            !logged
                .iter()
                .any(|event| event == "writer_authority_claimed"),
            "no claim: {logged:?}"
        );
        let retained = AttemptView {
            installation_id: files.installation_id.clone(),
            scope_id: files.scope_id.clone(),
            lineage: lineage.clone(),
            epoch,
            nonce: site.attempt.clone(),
            base_set_id: h_seed.set_id.clone(),
            base_epoch: h_seed.epoch,
            base_sequence: h_seed.sequence,
            outcome: AttemptOutcome::Unresolved {
                stage: Some(stage.into()),
            },
        };
        assert_eq!(
            image_root::attempts(&files, &lineage, epoch)?,
            std::slice::from_ref(&retained),
            "I_A at {stage}, with no receipt and no Q"
        );
        let a_dir = epoch_dir.join(format!("a-{}", site.attempt));
        let image = read(&a_dir.join("image.json"));
        assert_eq!(image["stage"], stage, "{image}");
        match crash {
            // Restored: the image witness names the database's exact bytes, H_seed's commits.
            Crash::Restored => {
                let database = std::fs::read(a_dir.join("database.vlite")).unwrap();
                assert_eq!(
                    image["restored"],
                    json!({"commits": h_seed.sequence, "bytes": database.len(), "database_sha256": sha256_of(&database)}),
                    "{image}"
                );
            }
            // Replaying: a partial image, never marked restored.
            Crash::Replaying => assert_eq!(image["restored"], Value::Null, "{image}"),
        }
        let history = epoch_dir.join("history");
        let a_intent = epoch_dir
            .join("intents")
            .join(format!("a-{}.json", site.attempt));
        let a_registration = history.join(format!("{}.json", site.attempt));
        let a_request = history.join(format!("{}.claim.json", site.attempt));
        assert!(!a_request.exists(), "A sent no claim request");
        let kept = (
            file_digests(&a_dir),
            digest(&a_intent),
            digest(&a_registration),
        );
        let ledger = read(&ledger_path);
        let charges_of = |ledger: &Value, owner: &str| -> Vec<Value> {
            ledger["reservations"]
                .as_array()
                .expect("the ledger's charges")
                .iter()
                .filter(|charge| charge["owner"] == owner)
                .cloned()
                .collect()
        };
        let a_charges = charges_of(&ledger, &site.attempt);
        match crash {
            // Restored, A released its whole restore reservation once: its bytes count in U.
            Crash::Restored => assert_eq!(a_charges, Vec::<Value>::new(), "{ledger}"),
            // Killed mid-restore, A keeps its restore's charge (decision 24(j)).
            Crash::Replaying => {
                let [charge] = a_charges.as_slice() else {
                    panic!("A's one charge: {ledger}")
                };
                assert_eq!(charge["work"], "restore", "{ledger}");
            }
        }
        assert_eq!(
            fixture.show("show-killed", &files)?,
            seeded.recovering,
            "exactly R(E), revision and ETag included"
        );
        // E's membership: A's member, registered before its reservation, and no claim request.
        assert_eq!(
            epoch_objects(fixture, &files, epoch)?,
            (vec![], membership_names(1, &[])),
            "no claim receipt"
        );
        // B, on the same root at the same E, with a fresh nonce.
        let capability = fixture.capability(&format!("{case}-b"))?;
        let mut b = fixture.spawn_writer("writer-b", files.disposable().control(&capability))?;
        let mut control = b.wait_control(soon(30))?;
        control.go()?;
        let fresh = control.wait_attempt(&expected, soon(30))?;
        assert_ne!(fresh.attempt, site.attempt, "a fresh nonce");
        control.continue_attempt()?;
        let port = b.wait_listening(soon(30))?;
        let confirmed = b
            .wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?
            .fields;
        assert_eq!(
            (
                confirmed["epoch"].as_u64(),
                confirmed["attempt_prefix"].as_str()
            ),
            (Some(epoch), Some(&fresh.attempt[..8])),
            "{confirmed}"
        );
        let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
        assert_eq!(
            successor::check_answer("GET /ready", &ready, 200, None, epoch),
            Ok(())
        );
        for (id, vector) in Seeded::records() {
            let path = format!("/v1/vectors/{id}");
            let what = format!("GET {path}");
            let get = port.call(&RequestSpec::get(&path), soon(10))?;
            assert_eq!(
                successor::check_answer(&what, &get, 200, None, epoch)
                    .and_then(|()| successor::check_record(&what, &get, id, &vector)),
                Ok(())
            );
        }
        let served = fixture.show("show-served", &files)?;
        let h_b =
            successor::check_serving(&seeded.recovering, &served).expect("S_B(E, H_B; H_seed)");
        assert!(h_b.set_id != h_seed.set_id, "H_B is B's own head: {h_b:?}");
        // R_B, with no Q_B, and A as the kill left it.
        let mut attempts = image_root::attempts(&files, &lineage, epoch)?;
        let position = attempts
            .iter()
            .position(|attempt| attempt.nonce == fresh.attempt)
            .expect("B's attempt");
        let r_b = attempts.remove(position);
        assert_eq!(
            successor::check_attempt(std::slice::from_ref(&r_b), epoch, &h_seed),
            Ok(r_b.clone()),
            "R_B, with no Q_B"
        );
        assert_eq!(
            attempts,
            [retained],
            "A, never resumed, adopted or quarantined"
        );
        assert_eq!(
            (
                file_digests(&a_dir),
                digest(&a_intent),
                digest(&a_registration)
            ),
            kept,
            "A's image, intent and registration, byte for byte"
        );
        // D6, asserted: B's registration and claim request are B's own, and A still has none.
        let registration = read(&history.join(format!("{}.json", fresh.attempt)));
        assert_eq!(
            (
                registration["operation_id"].as_str(),
                registration["child"].as_str()
            ),
            (
                Some(format!("start-{}", fresh.attempt).as_str()),
                Some(format!("a-{}", fresh.attempt).as_str())
            ),
            "{registration}"
        );
        assert_eq!(registration["process"]["pid"], b.pid(), "{registration}");
        assert!(
            history
                .join(format!("{}.claim.json", fresh.attempt))
                .is_file(),
            "B's claim request"
        );
        assert!(!a_request.exists(), "still no claim request for A");
        // D6, asserted: A's charge stays exactly as the kill left it.
        assert_eq!(
            charges_of(&read(&ledger_path), &site.attempt),
            a_charges,
            "A's charge, as it was"
        );
        Ok(())
    });
}

s7_test! {
    /// C01, a restored attempt crashes before its claim, on the seeded base (ruling (b)). A
    /// starts at E=3 from R(3), parks once restored, before its claim
    /// (`after-restore-before-claim@1`), and is killed there by its pid: it never listened,
    /// and leaves no receipt, no claim request and no Q. Its image stays at `restored`, its
    /// witness naming the database's exact bytes, which stay byte for byte with its intent and
    /// registration, and the record stays exactly R(3). B starts at 3 on the same root with a
    /// fresh nonce, restores H_seed, claims and reaches S_B(3, H_B; H_seed): `/ready` 200 and
    /// each seed record 200 with its vector, R_B present and Q_B absent. D6, asserted: A's
    /// registration stays with no claim request beside B's own registration and claim
    /// request, so A is never resumed; and A, whose restore released its reservation once
    /// restored, keeps its bytes on the volume, where U counts them, with no ledger charge.
    /// S6's classification of A is INCOMPLETE.
    fn c01_a_crash_before_the_claim_is_kept_not_resumed() {
        killed_then_fresh("c01", Crash::Restored);
    }
}

s7_test! {
    /// B11, a replay crash, on the seeded base (ruling (b); decision 22 addendum (iv)): H_seed
    /// holds two archived checkpoints. A starts at E=3 from R(3), parks at its second replayed
    /// frame (`during-restore-replay@2`), and is killed there by its pid: no HTTP, no claim and
    /// no receipt. Its intent and its partial image stay at `intent`, and the kill leaves no Q.
    /// The record stays exactly R(3), revision and ETag included. B starts at 3 on the same
    /// root with a fresh nonce, restores H_seed into its own attempt, claims and reaches
    /// S_B(3, H_B; H_seed), with `/ready` 200, both seed records 200, R_B and no Q_B, while A's
    /// partial bytes stay as they were and never become B's. D6, asserted: no-resume history
    /// as in C01, and A's restore charge kept in the ledger (decision 24(j)), unchanged by B.
    /// S6's classification of A, with its process-death and provenance evidence, is
    /// INCOMPLETE.
    fn b11_a_replay_crash_is_kept_not_resumed() {
        killed_then_fresh("b11", Crash::Replaying);
    }
}

// The storage-full injection (decision 22(b)): its journal check.

s7_test! {
    /// The storage-full injection's journal check, on synthetic events. Its armed and consumed
    /// events are found by name from the cursor on, and only the exact detail, the injection's
    /// phase and occurrence, is its own: another phase, another occurrence, a missing key, an
    /// extra key or no detail is refused with its reason. No event yet is undecided.
    fn storage_full_events_match_the_injection_exactly() {
        let two = NonZeroU32::new(2).unwrap();
        let download = StorageFullPhase::DownloadWrite;
        assert_eq!((download.name(), StorageFullPhase::ReplayWrite.name()), ("download-write", "replay-write"));
        let event = |name: &str, detail: Value| journal_line(name, Value::Null, detail);
        let detail = json!({"phase": "download-write", "occurrence": 2});
        let other = event("archive_trigger_consumed", Value::Null);
        let events = [other.clone(), event("storage_full_armed", detail.clone()), other, event("storage_full_consumed", detail)];
        assert_eq!(control::storage_full_event(&events, 0, "storage_full_armed", download, two), Some(Ok(1)));
        assert_eq!(control::storage_full_event(&events, 0, "storage_full_consumed", download, two), Some(Ok(3)));
        // From the cursor on: an earlier event is not this injection's, and none yet is undecided.
        assert_eq!(control::storage_full_event(&events, 2, "storage_full_armed", download, two), None);
        assert_eq!(control::storage_full_event(&events[..3], 2, "storage_full_consumed", download, two), None);
        // Only the exact detail is the injection's.
        for (why, detail) in [
            ("another phase", json!({"phase": "replay-write", "occurrence": 2})),
            ("another occurrence", json!({"phase": "download-write", "occurrence": 1})),
            ("no occurrence", json!({"phase": "download-write"})),
            ("an extra key", json!({"phase": "download-write", "occurrence": 2, "attempt": "0123"})),
            ("no detail", Value::Null),
        ] {
            let events = [event("storage_full_consumed", detail)];
            let refused = control::storage_full_event(&events, 0, "storage_full_consumed", download, two).expect(why).expect_err(why);
            assert!(refused.starts_with("journal event 0, storage_full_consumed, names"), "{why}: {refused}");
        }
    }
}

// F01 and F02: a real StorageFull on the restore's own writes (decision 22(b)).

/// Where F01 and F02 fail A's restore once with a real `StorageFull`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// F01: the base database's download write, armed before `continue`, on H1.
    Download,
    /// F02: the next replay write once A parks at its second replayed frame
    /// (`during-restore-replay@2`), armed there, on the seeded base.
    Replay,
}

/// F01 and F02. A's restore fails once with a real `StorageFull` on its own payload write
/// (decision 22(b), S2d's `inject-storage-full`). A refuses 507 `writer_image_space_insufficient`
/// before it binds, is quarantined at `intent` with no receipt, and keeps its restore's charge.
/// The record stays exactly R(E), and a fresh B at the same E on the same root reaches S_B.
fn storage_full_then_fresh(case: &str, fault: Fault) {
    run_case(case, |fixture| {
        let files = fixture.authority_files(case)?;
        let (recovering, base, seeds) = match fault {
            Fault::Download => {
                let boot = fixture.bootstrap("boot", &files)?;
                (boot.recovering.clone(), boot.base().clone(), Vec::new())
            }
            Fault::Replay => {
                let seeded = fixture.bootstrap_seeded("boot", &files, soon(120))?;
                (
                    seeded.recovering.clone(),
                    seeded.base().clone(),
                    Seeded::records(),
                )
            }
        };
        let (epoch, lineage) = (recovering.epoch, recovering.lineage.clone());
        let expected = AttemptExpectation {
            tenant: files.scope_id.clone(),
            epoch,
        };
        let ledger_path = files.image_root.join("capacity-v1/ledger.json");
        let read = |path: &Path| -> Value {
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
        };
        let charges_of = |ledger: &Value, owner: &str| -> Vec<Value> {
            ledger["reservations"]
                .as_array()
                .expect("the ledger's charges")
                .iter()
                .filter(|charge| charge["owner"] == owner)
                .cloned()
                .collect()
        };
        // A, with a control. An injection names the announced attempt.
        let capability = fixture.capability(&format!("{case}-a"))?;
        let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
        let mut control = a.wait_control(soon(30))?;
        control.go()?;
        let early = control
            .inject_storage_full(StorageFullPhase::DownloadWrite, NonZeroU32::MIN, soon(10))
            .expect_err("no attempt announced yet");
        assert!(
            early.message().contains("wait for it first")
                && early.message().contains("nothing was sent"),
            "{early}"
        );
        let site = control.wait_attempt(&expected, soon(30))?;
        let refused = |error: HarnessError| {
            assert_eq!(
                refusals::reported(&error),
                WRITER_IMAGE_SPACE_INSUFFICIENT.expected(),
                "{error}"
            )
        };
        let injection: Injection = match fault {
            // The attempt gate: armed before `continue`, at the base's one download write.
            Fault::Download => {
                let injection = control.inject_storage_full(
                    StorageFullPhase::DownloadWrite,
                    NonZeroU32::MIN,
                    soon(10),
                )?;
                // A can refuse and exit before continue's own reply is written.
                if let Err(error) = control.continue_attempt() {
                    refused(error);
                }
                injection
            }
            // At the second replayed frame's arrival: the next replay write fails.
            Fault::Replay => {
                let parked = control.arm(
                    BarrierPoint::DuringRestoreReplay,
                    BarrierScope::Attempt,
                    NonZeroU32::new(2).unwrap(),
                )?;
                control.continue_attempt()?;
                control.wait_arrival(&parked, soon(60))?;
                let injection = control.inject_storage_full(
                    StorageFullPhase::ReplayWrite,
                    NonZeroU32::MIN,
                    soon(10),
                )?;
                // A can refuse and exit before release's own reply is written.
                if let Err(error) = control.release(&parked, soon(30)) {
                    refused(error);
                }
                injection
            }
        };
        // The injection is one-shot: a second is refused, with nothing sent.
        let again = control
            .inject_storage_full(StorageFullPhase::ReplayWrite, NonZeroU32::MIN, soon(10))
            .expect_err("one-shot");
        assert!(
            again.message().contains("one-shot") && again.message().contains("nothing was sent"),
            "{again}"
        );
        // A's write failed with StorageFull: 507 before the bind, with no restore and no claim.
        let status = a.wait_exit(soon(30))?;
        assert_eq!(status.code(), Some(1), "{status:?}");
        control.wait_storage_full_consumed(&injection, soon(10))?;
        let logged: Vec<String> = a
            .events_after_exit()?
            .into_iter()
            .map(|event| event.event)
            .collect();
        for event in ["writer_image_restored", "writer_authority_claimed"] {
            assert!(
                !logged.iter().any(|logged| logged == event),
                "{event}: {logged:?}"
            );
        }
        let line = a.refusal().expect("A's structured startup error");
        assert_eq!(
            (line.code.as_deref(), line.status),
            (
                Some(WRITER_IMAGE_SPACE_INSUFFICIENT.code),
                Some(WRITER_IMAGE_SPACE_INSUFFICIENT.status)
            ),
            "{line:?}"
        );
        assert!(!listening(&a), "no HTTP: the restore fails before the bind");
        assert!(
            a.journal_violations().is_empty(),
            "{:?}",
            a.journal_violations()
        );
        let attempts = image_root::attempts(&files, &lineage, epoch)?;
        let [attempt] = attempts.as_slice() else {
            panic!("A's attempt: {attempts:#?}")
        };
        let AttemptOutcome::Quarantined {
            quarantined_unix_ms,
            ..
        } = &attempt.outcome
        else {
            panic!("Q_A: {attempt:#?}")
        };
        let q_a = AttemptView {
            installation_id: files.installation_id.clone(),
            scope_id: files.scope_id.clone(),
            lineage: lineage.clone(),
            epoch,
            nonce: site.attempt.clone(),
            base_set_id: base.set_id.clone(),
            base_epoch: base.epoch,
            base_sequence: base.sequence,
            outcome: AttemptOutcome::Quarantined {
                reason: WRITER_IMAGE_SPACE_INSUFFICIENT.code.into(),
                stage: "intent".into(),
                claim: None,
                quarantined_unix_ms: *quarantined_unix_ms,
            },
        };
        assert_eq!(
            attempt, &q_a,
            "Q_A(writer_image_space_insufficient, intent), with no receipt"
        );
        // E's membership: A's member, registered before its reservation, and no claim request.
        assert_eq!(
            epoch_objects(fixture, &files, epoch)?,
            (vec![], membership_names(1, &[])),
            "no claim receipt"
        );
        assert_eq!(
            fixture.show("show-refused", &files)?,
            recovering,
            "exactly R(E)"
        );
        // D6, asserted: the failed restore keeps its charge, since its bytes may be on the volume.
        let ledger = read(&ledger_path);
        let a_charges = charges_of(&ledger, &site.attempt);
        let [charge] = a_charges.as_slice() else {
            panic!("A's one charge: {ledger}")
        };
        assert_eq!(charge["work"], "restore", "{ledger}");
        // B, on the same root at the same E, with a fresh nonce: S_B(E, H_B; base).
        let capability = fixture.capability(&format!("{case}-b"))?;
        let mut b = fixture.spawn_writer("writer-b", files.disposable().control(&capability))?;
        let mut control = b.wait_control(soon(30))?;
        control.go()?;
        let fresh = control.wait_attempt(&expected, soon(30))?;
        assert_ne!(fresh.attempt, site.attempt, "a fresh nonce");
        control.continue_attempt()?;
        let port = b.wait_listening(soon(30))?;
        let confirmed = b
            .wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?
            .fields;
        assert_eq!(
            (
                confirmed["epoch"].as_u64(),
                confirmed["attempt_prefix"].as_str()
            ),
            (Some(epoch), Some(&fresh.attempt[..8])),
            "{confirmed}"
        );
        let ready = port.call(&RequestSpec::get("/ready"), soon(10))?;
        assert_eq!(
            successor::check_answer("GET /ready", &ready, 200, None, epoch),
            Ok(())
        );
        for (id, vector) in &seeds {
            let path = format!("/v1/vectors/{id}");
            let what = format!("GET {path}");
            let get = port.call(&RequestSpec::get(&path), soon(10))?;
            assert_eq!(
                successor::check_answer(&what, &get, 200, None, epoch)
                    .and_then(|()| successor::check_record(&what, &get, *id, vector)),
                Ok(())
            );
        }
        let served = fixture.show("show-served", &files)?;
        let h_b = successor::check_serving(&recovering, &served).expect("S_B(E, H_B; base)");
        assert!(h_b.set_id != base.set_id, "H_B is B's own head: {h_b:?}");
        let mut attempts = image_root::attempts(&files, &lineage, epoch)?;
        let position = attempts
            .iter()
            .position(|attempt| attempt.nonce == fresh.attempt)
            .expect("B's attempt");
        let r_b = attempts.remove(position);
        assert_eq!(
            successor::check_attempt(std::slice::from_ref(&r_b), epoch, &base),
            Ok(r_b.clone()),
            "R_B, with no Q_B"
        );
        assert_eq!(attempts, [q_a], "Q_A, as it was");
        assert_eq!(
            charges_of(&read(&ledger_path), &site.attempt),
            a_charges,
            "A's charge, as it was"
        );
        Ok(())
    });
}

s7_test! {
    /// F01, a real `StorageFull` on the base's download (decision 22(b); decision 16a's download
    /// I/O translation). A starts at E=2 from R(2), and before `continue` its one download write
    /// is armed to fail: H1's 32-byte database downloads in one write, as every base under 8 MiB
    /// does. A refuses 507 `writer_image_space_insufficient` before it binds, with no restore
    /// and no claim, and the injection is consumed. Q_A is at `intent`, with no receipt, and the
    /// record stays exactly R(2). A fresh B at 2 on the same root reaches S_B(2, H_B; H1). D6,
    /// asserted: A's failed restore keeps its charge, unchanged by B. S6's classification of A
    /// is INCOMPLETE.
    fn f01_a_download_storage_full_refuses_507_at_intent() {
        storage_full_then_fresh("f01", Fault::Download);
    }
}

s7_test! {
    /// F02, a real `StorageFull` on a replay write, on the seeded base (ruling (b)). A starts at
    /// E=3 from R(3) and parks at its second replayed frame (`during-restore-replay@2`); there
    /// its next replay write is armed to fail, and A is released. A refuses 507
    /// `writer_image_space_insufficient` before it binds, with no successful restore or claim,
    /// and the injection is consumed. Q_A is at `intent`, not `restored`, with no receipt, and
    /// the record stays exactly R(3). A fresh B at 3 on the same root restores every frame and
    /// reaches S_B(3, H_B; H_seed), serving both seed records. D6, asserted: A's failed restore
    /// keeps its charge, unchanged by B. S6's classification of A is INCOMPLETE.
    fn f02_a_replay_storage_full_refuses_507_at_intent() {
        storage_full_then_fresh("f02", Fault::Replay);
    }
}

// B01, B02 and B10: a serving A on the seeded base races a transfer.

/// A's own write in B01 and B02: an ID that neither the seed records (1 and 2) nor the
/// successor's probes ([`seeded_probes`]) use.
const TAIL: u64 = 5_000_001;
/// The tail's vector.
const TAIL_VECTOR: [f32; 3] = [4.0, -2.0, 0.5];
/// The write a fenced A is probed with (rule 5); it is never admitted.
const FENCED_PUT: u64 = 5_000_002;
/// The read no row writes, as B03's successor probes it (rule 14).
const SEEDED_ABSENT: u64 = 4_000_000_001;

/// Rule 11's probes on the seeded base, as B03 makes them: the absent read, both seed records
/// with their vectors, and the designated write.
fn seeded_probes() -> SuccessorProbes {
    SuccessorProbes {
        absent: SEEDED_ABSENT,
        seeds: Seeded::records(),
        designated: 7,
        vector: vec![0.25, -1.5, 3.0],
    }
}

/// `PUT /v1/vectors/{id}` with `vector`.
fn put_vector(id: u64, vector: &[f32]) -> RequestSpec {
    RequestSpec::put_json(&format!("/v1/vectors/{id}"), &json!({ "vector": vector }))
}

/// Sends `request` alone on `port` and asserts its exact oracle (rule 2,
/// `successor::check_answer`): `status`, the refusal's `code`, and `x-vlite-epoch` `epoch`.
fn answered(
    port: &DataPort,
    request: RequestSpec,
    status: u16,
    code: Option<&str>,
    epoch: u64,
) -> HarnessResult<HttpObservation> {
    let what = format!("{request:?}");
    let answer = port.call(&request, soon(10))?;
    assert_eq!(
        successor::check_answer(&what, &answer, status, code, epoch),
        Ok(())
    );
    Ok(answer)
}

/// Rule 5: a fenced A refuses a read, a write and `/ready` with 503
/// `writer_authority_unavailable`, at its own epoch.
fn refuses_every_route(port: &DataPort, epoch: u64) -> HarnessResult<()> {
    for request in [
        RequestSpec::get(&format!("/v1/vectors/{SEEDED_ABSENT}")),
        put_vector(FENCED_PUT, &TAIL_VECTOR),
        RequestSpec::get("/ready"),
    ] {
        answered(
            port,
            request,
            503,
            Some("writer_authority_unavailable"),
            epoch,
        )?;
    }
    Ok(())
}

/// A's `writer_fenced`: fenced at its own `epoch` by the transferred `epoch + 1`.
fn fenced_by_the_transfer(a: &WriterProcess, epoch: u64) -> HarnessResult<LogEvent> {
    let fenced = a.wait_event(soon(15), "writer_fenced", |_| true)?;
    assert_eq!(
        (
            fenced.fields["local_epoch"].as_u64(),
            fenced.fields["observed_epoch"].as_u64()
        ),
        (Some(epoch), Some(epoch + 1)),
        "{}",
        fenced.fields
    );
    Ok(fenced)
}

/// How many of `events` are `name`.
fn named_count(events: &[LogEvent], name: &str) -> usize {
    events.iter().filter(|event| event.event == name).count()
}

/// T(X): the transfer's exact outcome, recovering at the next epoch with no writer and no head,
/// and `x` frozen as the base, with the revision and ETag `after` read.
fn transferred_to(
    current: &AuthorityView,
    x: &bootstrap::Head,
    after: &AuthorityView,
) -> AuthorityView {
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

/// Both of the fixture's containers, listed whole, by container and name (rule 7).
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

/// Rule 7: nothing listed at `earlier` is gone. A data object is written only by create, so it
/// also keeps its ETag and length; the coordination container's records are rewritten in place
/// by conditional writes, so only their presence is checked.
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

/// An attempt's directory under `files`' image root, `<fp>/e-<E:020>/a-<nonce>`, where the
/// fingerprint is the SHA-256 of the installation, scope and lineage (section 1).
fn attempt_dir(files: &fixture::AuthorityFiles, lineage: &str, epoch: u64, nonce: &str) -> PathBuf {
    let identity = [
        files.installation_id.as_str(),
        files.scope_id.as_str(),
        lineage,
    ]
    .join("\0");
    files
        .image_root
        .join(sha256_of(identity.as_bytes()))
        .join(format!("e-{epoch:020}"))
        .join(format!("a-{nonce}"))
}

/// A bounded poll of A's archive status view (decision 12c) until its checkpoint at `sequence`
/// is recorded and no cycle runs: the runtime records `last_checkpoint_sequence` only once the
/// checkpoint's head CAS and receipt are confirmed, and `running` holds until the cycle ends.
/// It is a poll of an observable, not a timed wait; B10 never sends it (contract 5).
fn archived(port: &DataPort, sequence: u64, epoch: u64) -> HarnessResult<Value> {
    let deadline = soon(30);
    loop {
        let view = answered(
            port,
            RequestSpec::get("/v1/admin/cloud-backup"),
            200,
            None,
            epoch,
        )?
        .json()?;
        let recorded = view["status"]["archive"]["last_checkpoint_sequence"].as_u64();
        if recorded == Some(sequence) && view["running"] == json!(false) {
            return Ok(view);
        }
        assert!(
            Instant::now() < deadline,
            "no checkpoint at {sequence}: {view}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A serving on the seeded base, for B01, B02 and B10.
struct SeededServing {
    files: fixture::AuthorityFiles,
    lineage: String,
    epoch: u64,
    a: WriterProcess,
    control: Control,
    port: DataPort,
    /// S_A(E,H_A), once A's worker took its baseline (rule 13).
    s_a: AuthorityView,
    h_a: bootstrap::Head,
    /// R_A, A's one attempt at E: claimed, with no Q.
    r_a: AttemptView,
}

/// Starts A at E=3 on the seeded base (ruling 1), with a control and no barrier, and waits for
/// its worker's baseline (rule 13). `show` is then exactly S_A(E,H_A): serving, with A present,
/// H_A A's own head at E at C0, H_seed's sequence, and H_seed still the base. R_A, A's one
/// attempt, binds A's nonce and H_seed with no Q, and A serves both seed records.
fn seeded_serving(fixture: &mut Fixture, label: &str) -> HarnessResult<SeededServing> {
    let files = fixture.authority_files(label)?;
    let seeded = fixture.bootstrap_seeded("boot", &files, soon(120))?;
    let (epoch, h_seed, lineage) = (
        seeded.epoch(),
        seeded.base().clone(),
        seeded.lineage().to_owned(),
    );
    let expected = AttemptExpectation {
        tenant: files.scope_id.clone(),
        epoch,
    };
    let capability = fixture.capability(&format!("{label}-a"))?;
    let mut a = fixture.spawn_writer("writer-a", files.disposable().control(&capability))?;
    let mut control = a.wait_control(soon(30))?;
    control.go()?;
    let site = control.wait_attempt(&expected, soon(30))?;
    control.continue_attempt()?;
    let port = a.wait_listening(soon(30))?;
    a.wait_event(soon(45), "writer_archive_baseline_confirmed", |_| true)?;
    a.wait_event(soon(45), "writer_archive_initial_base_published", |_| true)?;
    let served = fixture.show("show-baseline", &files)?;
    let h_a = served.head.clone().expect("H_A");
    let s_a = AuthorityView {
        phase: Phase::Serving,
        writer_present: true,
        head: Some(h_a.clone()),
        revision: served.revision.clone(),
        etag: served.etag.clone(),
        ..seeded.recovering.clone()
    };
    assert_eq!(served, s_a, "S_A(E,H_A), with H_seed still the base");
    assert_eq!(
        (h_a.epoch, h_a.sequence),
        (epoch, h_seed.sequence),
        "H_A is epoch E's head at C0"
    );
    assert!(
        h_a.set_id != h_seed.set_id,
        "H_A is A's own baseline: {h_a:?}"
    );
    let attempts = image_root::attempts(&files, &lineage, epoch)?;
    let [r_a] = attempts.as_slice() else {
        panic!("exactly A's attempt at E={epoch}: {attempts:#?}")
    };
    assert!(
        matches!(&r_a.outcome, AttemptOutcome::Claimed(claim) if claim.claim_epoch == epoch),
        "R_A and no Q_A: {r_a:#?}"
    );
    assert_eq!(
        (
            r_a.nonce.as_str(),
            r_a.base_set_id.as_str(),
            r_a.base_sequence
        ),
        (
            site.attempt.as_str(),
            h_seed.set_id.as_str(),
            h_seed.sequence
        ),
        "R_A binds A's nonce and H_seed"
    );
    for (id, vector) in Seeded::records() {
        let path = format!("/v1/vectors/{id}");
        let what = format!("GET {path}");
        let answer = port.call(&RequestSpec::get(&path), soon(10))?;
        assert_eq!(
            successor::check_answer(&what, &answer, 200, None, epoch)
                .and_then(|()| successor::check_record(&what, &answer, id, &vector)),
            Ok(())
        );
    }
    let r_a = r_a.clone();
    Ok(SeededServing {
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

s7_test! {
    /// B01, a head CAS loses to a transfer, on the seeded base (ruling 1), so H1 reads as H_seed.
    /// A serves at E=3 from its worker's baseline H_A and writes one record. With A's monitor and
    /// shutdown parked, an archive trigger (a control `OK`, not an HTTP success) starts a
    /// checkpoint, which uploads its objects, passes its authorization and parks immediately
    /// before its head CAS (`before-head-cas@1`). A transfer from A's control host, conditioned on
    /// the `show` just before it, takes the record to exactly T(H_A) at E+1. Released, A's head
    /// write, conditioned on the ETag it observed before the transfer, loses its compare-and-swap
    /// (a Blob 412), and the archive's ownership latch fences A (E, E+1): the checkpoint fails 503
    /// `writer_authority_unavailable`. The record stays exactly T(H_A), revision and ETag
    /// included, until B starts at E+1 on its own root and reaches S_B(E+1, H_B; H_A) without A's
    /// unarchived record, while A refuses every route, before B and after it. A exits 1 once
    /// unparked, R_A stays with no startup Q invented, R_B is present with no Q_B, and every object
    /// listed stays, the checkpoint's uploads included. D6, those uploads' classification as
    /// inventory debt, is INCOMPLETE.
    fn b01_a_lost_head_cas_never_moves_the_transferred_record() {
        run_case("b01", |fixture| {
            let SeededServing { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = seeded_serving(fixture, "b01")?;
            // Step 1: a record to archive; park the monitor and the shutdown; the checkpoint parks before its head CAS.
            answered(&port, put_vector(TAIL, &TAIL_VECTOR), 204, None, epoch)?;
            let before = listing(fixture)?;
            let parked = control.arm(BarrierPoint::BeforeHeadCas, BarrierScope::Attempt, NonZeroU32::MIN)?;
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            // Rule 6: everything up to the monitor's unpark, B's start included, fits the control timeout (30 s).
            let bound = soon(25);
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            control.archive_trigger(soon(15))?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 2: uploaded and authorized, and no head moved. Transfer: exactly T(H_A).
            let listed = listing(fixture)?;
            let data = fixture.containers().data().to_owned();
            let uploaded: Vec<&String> = listed.keys().filter(|key| key.0 == data && !before.contains_key(*key)).map(|key| &key.1).collect();
            assert!(!uploaded.is_empty(), "the checkpoint uploaded its objects");
            let current = fixture.show("show-parked", &files)?;
            assert_eq!(current, s_a, "still S_A(E,H_A): the head CAS is not sent yet");
            let transfer = control.prepare_transfer(&current)?;
            let t = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &t), Ok(()));
            assert_eq!(t, transferred_to(&current, &h_a, &t), "T(H_A)");
            // Step 3: released, the head write loses its compare-and-swap, and the archive's latch fences A.
            control.release(&parked, soon(30))?;
            let fenced = fenced_by_the_transfer(&a, epoch)?;
            let failed = a.wait_event(soon(15), "cloud_backup_archive_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the checkpoint's failure");
            // Before B, exactly T(H_A), revision and ETag included; every object listed stays.
            assert_eq!(fixture.show("show-released", &files)?, t, "exactly T(H_A): the lost head write moved nothing");
            nothing_deleted(fixture, &listed, "B01")?;
            // Step 4: the shutdown waits parked while A refuses every route.
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            refuses_every_route(&port, epoch)?;
            // Step 5: B at E+1 from H_A, on its own root, while A is parked: S_B(E+1, H_B; H_A),
            // without A's unarchived record (the accepted tail loss).
            let b = fixture.start_successor("writer-b", &files, "b", &t, &seeded_probes(), bound)?;
            assert_eq!((b.epoch, &b.base, b.head.epoch), (epoch + 1, &h_a, epoch + 1));
            answered(&b.port, RequestSpec::get(&format!("/v1/vectors/{TAIL}")), 404, Some("not_found"), epoch + 1)?;
            // After B, exactly S_B, and A still refuses every route.
            assert_eq!(fixture.show("show-after-b", &files)?, b.record, "S_B(E+1, H_B; H_A)");
            refuses_every_route(&port, epoch)?;
            // Step 6: A exits 1; R_A stays with no Q_A, R_B is B's one attempt, and nothing is deleted.
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_fenced", 1), ("cloud_backup_archive_failed", 1), ("writer_archive_position_unknown", 0)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, [r_a], "R_A, and no startup Q invented");
            assert_eq!(image_root::attempts(&b.files, &lineage, epoch + 1)?, std::slice::from_ref(&b.attempt), "R_B, and no Q_B");
            nothing_deleted(fixture, &listed, "B01, after B")?;
            Ok(())
        });
    }
}

/// B01's reverse ordering (S5's control-host T races, section 2), on the seeded base. A's
/// checkpoint parks before its head CAS as in B01, and `show` then reads S_A(E,H_A): the
/// observation a racing transfer would be conditioned on. Released before any transfer, the head
/// CAS wins: the checkpoint is recorded, and `show` reads exactly S_A(E,H_A2), with H_A2 A's
/// checkpoint at C0+1 in H_A's set, which holds A's record.
///
/// With `stale`, the transfer is conditioned on the parked S_A(E,H_A): A's control host observes
/// S_A(E,H_A2) and refuses it `authority_mismatch`, with no CAS, so the record stays exactly
/// S_A(E,H_A2). Unparked, the monitor rechecks and keeps A serving, and A stops cleanly. Without
/// it, the transfer is conditioned on S_A(E,H_A2) and selects H_A2 as the base: exactly
/// T(H_A2). The unparked monitor fences A (E, E+1), A refuses every route and exits 1, and B at
/// E+1 restores H_A2 and reads A's record back. Either way R_A stays with no Q_A.
fn b01_reverse(case: &str, stale: bool) {
    run_case(case, |fixture| {
        let SeededServing {
            files,
            lineage,
            epoch,
            a,
            mut control,
            port,
            s_a,
            h_a,
            r_a,
        } = seeded_serving(fixture, case)?;
        let c0 = h_a.sequence;
        answered(&port, put_vector(TAIL, &TAIL_VECTOR), 204, None, epoch)?;
        let parked = control.arm(
            BarrierPoint::BeforeHeadCas,
            BarrierScope::Attempt,
            NonZeroU32::MIN,
        )?;
        let monitor = control.park(ParkTask::Monitor, soon(15))?;
        assert!(
            monitor.entered.is_some(),
            "the monitor waits at its park point: {monitor:?}"
        );
        let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
        assert_eq!(
            shutdown.entered, None,
            "the shutdown enters its park point only once A stops"
        );
        control.archive_trigger(soon(15))?;
        control.wait_arrival(&parked, soon(30))?;
        let raced = fixture.show("show-parked", &files)?;
        assert_eq!(
            raced, s_a,
            "S_A(E,H_A): the observation a racing transfer takes"
        );
        // Released before any transfer, the head CAS wins: S_A(E,H_A2).
        control.release(&parked, soon(30))?;
        archived(&port, c0 + 1, epoch)?;
        let moved = fixture.show("show-moved", &files)?;
        let h_a2 = moved.head.clone().expect("H_A2");
        assert_eq!(
            (h_a2.epoch, h_a2.set_id.as_str(), h_a2.sequence),
            (epoch, h_a.set_id.as_str(), c0 + 1),
            "H_A2 is A's checkpoint at C0+1, in H_A's set"
        );
        let s_a2 = AuthorityView {
            head: Some(h_a2.clone()),
            revision: moved.revision.clone(),
            etag: moved.etag.clone(),
            ..s_a.clone()
        };
        assert_eq!(moved, s_a2, "S_A(E,H_A2)");
        assert!(
            moved.revision != s_a.revision && moved.etag != s_a.etag,
            "the head CAS wrote the record"
        );
        if stale {
            // The stale transfer: observed, refused, and never sent as a CAS.
            let refused = control
                .prepare_transfer(&raced)
                .expect_err("a transfer conditioned on S_A(E,H_A) is refused");
            assert_eq!(
                (refused.kind(), refused.code()),
                (Kind::Control, Some("authority_mismatch")),
                "{refused}"
            );
            let observed = a.journal_event(soon(10), |event| event.event == "transfer_observed")?;
            assert_eq!(
                observed.detail["etag"].as_str(),
                moved.etag.as_deref(),
                "the control observed S_A(E,H_A2): {}",
                observed.detail
            );
            assert_eq!(
                fixture.show("show-refused", &files)?,
                moved,
                "exactly S_A(E,H_A2): nothing was written"
            );
            // Unparked, the monitor rechecks twice and keeps A serving; only then is the journal
            // read whole, so a CAS, had one been sent, would be in it.
            let cursor = control.journal_cursor();
            control.unpark(ParkTask::Monitor)?;
            control.monitor_rechecked(cursor, soon(15))?;
            let transfer: Vec<String> = a
                .journal_events()
                .into_iter()
                .filter(|event| event.event.starts_with("transfer_"))
                .map(|event| event.event)
                .collect();
            assert_eq!(
                transfer,
                ["transfer_intent", "transfer_observed"],
                "observed, with no CAS"
            );
            answered(&port, RequestSpec::get("/ready"), 200, None, epoch)?;
            let get = answered(
                &port,
                RequestSpec::get(&format!("/v1/vectors/{TAIL}")),
                200,
                None,
                epoch,
            )?;
            assert_eq!(
                successor::check_record("A's record", &get, TAIL, &TAIL_VECTOR),
                Ok(())
            );
            control.unpark(ParkTask::Shutdown)?;
            let stopped = a.terminate(Duration::from_secs(20), Duration::from_secs(10))?;
            assert_eq!(stopped.status().code(), Some(0), "{}", stopped.describe());
            assert_eq!(named_count(&a.events_after_exit()?, "writer_fenced"), 0);
        } else {
            // The transfer from the new observation selects H_A2: exactly T(H_A2).
            let transfer = control.prepare_transfer(&moved)?;
            let t = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&moved, &transfer, &t), Ok(()));
            assert_eq!(t, transferred_to(&moved, &h_a2, &t), "T(H_A2)");
            control.unpark(ParkTask::Monitor)?;
            fenced_by_the_transfer(&a, epoch)?;
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            refuses_every_route(&port, epoch)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            assert_eq!(named_count(&a.events_after_exit()?, "writer_fenced"), 1);
            assert_eq!(
                fixture.show("show-after-a", &files)?,
                t,
                "T(H_A2) until B claims"
            );
            // B's baseline restores H_A2, A's record included.
            let b =
                fixture.start_successor("writer-b", &files, "b", &t, &seeded_probes(), soon(60))?;
            assert_eq!((b.epoch, &b.base), (epoch + 1, &h_a2));
            let get = answered(
                &b.port,
                RequestSpec::get(&format!("/v1/vectors/{TAIL}")),
                200,
                None,
                epoch + 1,
            )?;
            assert_eq!(
                successor::check_record("B's read of A's record", &get, TAIL, &TAIL_VECTOR),
                Ok(())
            );
            assert_eq!(
                fixture.show("show-after-b", &files)?,
                b.record,
                "S_B(E+1, H_B; H_A2)"
            );
        }
        assert_eq!(
            image_root::attempts(&files, &lineage, epoch)?,
            [r_a],
            "R_A, and no Q_A"
        );
        Ok(())
    });
}

s7_test! {
    /// B01's reverse ordering, the transfer from the won head (see `b01_reverse`): exactly
    /// T(H_A2), and B restores H_A2 with A's record.
    fn b01_reverse_the_won_head_is_the_transferred_base() {
        b01_reverse("b01-won", false);
    }
}

s7_test! {
    /// B01's reverse ordering, the stale transfer (see `b01_reverse`): refused
    /// `authority_mismatch` with no CAS, and A keeps serving S_A(E,H_A2).
    fn b01_reverse_a_stale_transfer_is_refused_without_a_cas() {
        b01_reverse("b01-stale", true);
    }
}

s7_test! {
    /// B02, the final-check residual, on the seeded base (ruling 1). A serves at E=3 from its
    /// worker's baseline H_A. With A's monitor and shutdown parked before the dispatch, a PUT of a
    /// new record parks on its own request at `after-final-authority-check-before-ack@1`: A has
    /// committed it locally and passed its last authority check and its local guard, and only the
    /// acknowledgement remains. A transfer from A's control host takes the record to exactly
    /// T(H_A), and B, on its own root, reaches S_B(E+1, H_B; H_A) while A holds the PUT, and
    /// answers 404 for the record. Released without A rechecking first, A acknowledges the PUT 204
    /// at E, after T: the explicitly permitted residual, not a zero-stale-ack test. The authority
    /// stays exactly S_B, and B still answers 404. Once the monitor runs it fences A (E, E+1), and A
    /// refuses every route and exits 1. R_A stays with no Q_A and R_B with no Q_B, and a scratch
    /// copy of A's database holds the record as its only commit after C0. D6, A's classification
    /// as an old owner, is INCOMPLETE.
    fn b02_a_final_checked_put_may_ack_after_the_transfer() {
        run_case("b02", |fixture| {
            let SeededServing { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = seeded_serving(fixture, "b02")?;
            let c0 = h_a.sequence;
            // Step 1: park the monitor and the shutdown before the dispatch.
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            // Rule 6: everything up to the monitor's unpark, B's start included, fits the control timeout (30 s).
            let bound = soon(25);
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            // Step 2: the PUT parks once committed and finally checked, before its acknowledgement.
            let request = port.next_request_id()?;
            let parked = control.arm(BarrierPoint::AfterFinalAuthorityCheckBeforeAck, BarrierScope::Request(request), NonZeroU32::MIN)?;
            let pending = port.begin_call(&put_vector(TAIL, &TAIL_VECTOR), soon(90))?;
            control.wait_arrival(&parked, soon(30))?;
            // Step 3: T(H_A), and B from H_A while A holds the PUT.
            let current = fixture.show("show-parked", &files)?;
            assert_eq!(current, s_a, "still S_A(E,H_A)");
            let transfer = control.prepare_transfer(&current)?;
            let t = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &t), Ok(()));
            assert_eq!(t, transferred_to(&current, &h_a, &t), "T(H_A)");
            let b = fixture.start_successor("writer-b", &files, "b", &t, &seeded_probes(), bound)?;
            assert_eq!((b.epoch, &b.base, b.head.epoch), (epoch + 1, &h_a, epoch + 1));
            let tail = || RequestSpec::get(&format!("/v1/vectors/{TAIL}"));
            answered(&b.port, tail(), 404, Some("not_found"), epoch + 1)?;
            // Step 4: released, the PUT is acknowledged 204 at E, after T: the permitted residual.
            control.release(&parked, soon(30))?;
            let acked = pending.finish(soon(30))?;
            assert_eq!(successor::check_answer("the selected PUT", &acked, 204, None, epoch), Ok(()), "{acked:?}");
            assert_eq!(fixture.show("show-acked", &files)?, b.record, "the authority stays exactly S_B(E+1, H_B; H_A)");
            answered(&b.port, tail(), 404, Some("not_found"), epoch + 1)?;
            // Step 5: once the monitor runs it fences A, which refuses every route and exits 1.
            control.unpark(ParkTask::Monitor)?;
            fenced_by_the_transfer(&a, epoch)?;
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            refuses_every_route(&port, epoch)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            assert_eq!(named_count(&a.events_after_exit()?, "writer_fenced"), 1);
            // Step 6: R_A and R_B with no Q, and A's own file holds the record as its only commit after C0.
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, std::slice::from_ref(&r_a), "R_A, and no fabricated Q");
            assert_eq!(image_root::attempts(&b.files, &lineage, epoch + 1)?, std::slice::from_ref(&b.attempt), "R_B, and no Q_B");
            let copy = fixture.attempt_copy(&files, &r_a, "a.vlite")?;
            assert_eq!(copy.revision(TAIL)?, Some(c0 + 1), "A's copy holds the record, at C0+1");
            let log = copy.log_after(c0)?;
            assert_eq!((log.base_sequence, log.last_sequence, log.head_sequence), (c0, c0 + 1, c0 + 1), "the record is the copy's only commit after C0");
            assert_eq!(fixture.show("show-after-a", &files)?, b.record, "still S_B(E+1, H_B; H_A)");
            Ok(())
        });
    }
}

s7_test! {
    /// B10, the private backup-state residual, on the seeded base (ruling 1). A serves at E=3 from
    /// its worker's baseline H_A. With A's monitor and shutdown parked, an archive trigger starts a
    /// cycle whose first status write, already past its local guard, parks before its atomic write
    /// (`before-backup-state-write@1`) holding the runtime's state, so no status view is sent to A
    /// while it waits (contract 5). A transfer from A's control host takes the record to exactly
    /// T(H_A), and B, on its own root, reaches S_B(E+1, H_B; H_A) and ends its initial-base cycle;
    /// B's state (hashed when present, section 2), its receipt and R_B are then read. Released,
    /// A's already-authorized status write finishes, and the cycle's ownership check fences A (E,
    /// E+1): the archive fails 503 `writer_authority_unavailable`, with no HTTP request involved.
    /// Under A's root only A's own `backup-state` changed, its `state.json` included. A's next PUT
    /// answers 503 `writer_authority_unavailable`. The authority stays exactly S_B; B's state,
    /// present, its receipt and R_B are unchanged, and B still serves both seed records. A exits 1
    /// once unparked, and R_A stays with no Q_A. D6, the retained open owner's classification, is
    /// INCOMPLETE.
    fn b10_a_late_backup_state_write_stays_private() {
        run_case("b10", |fixture| {
            let SeededServing { files, lineage, epoch, a, mut control, port, s_a, h_a, r_a } = seeded_serving(fixture, "b10")?;
            let digest = |path: &Path| sha256_of(&std::fs::read(path).unwrap());
            // Section 2: B's own state is hashed when present.
            let when_present = |path: &Path| std::fs::read(path).ok().map(|bytes| sha256_of(&bytes));
            let a_state = attempt_dir(&files, &lineage, epoch, &r_a.nonce).join("backup-state");
            let a_state = a_state.strip_prefix(&files.image_root).unwrap().to_path_buf();
            // Step 1: park the monitor and the shutdown; the cycle's first status write parks before its atomic write.
            let parked = control.arm(BarrierPoint::BeforeBackupStateWrite, BarrierScope::Attempt, NonZeroU32::MIN)?;
            let monitor = control.park(ParkTask::Monitor, soon(15))?;
            // Rule 6: everything up to the monitor's unpark, B's start included, fits the control timeout (30 s).
            let bound = soon(25);
            assert!(monitor.entered.is_some(), "the monitor waits at its park point: {monitor:?}");
            let shutdown = control.park(ParkTask::Shutdown, soon(15))?;
            assert_eq!(shutdown.entered, None, "the shutdown enters its park point only once A stops");
            control.archive_trigger(soon(15))?;
            control.wait_arrival(&parked, soon(30))?;
            let a_before = file_digests(&files.image_root);
            // Step 2: T(H_A), and B from H_A, whose initial-base cycle ends (rule 13); then B's state, receipt and R_B.
            let current = fixture.show("show-parked", &files)?;
            assert_eq!(current, s_a, "still S_A(E,H_A)");
            let transfer = control.prepare_transfer(&current)?;
            let t = fixture.show("show-transferred", &files)?;
            assert_eq!(bootstrap::check_transferred(&current, &transfer, &t), Ok(()));
            assert_eq!(t, transferred_to(&current, &h_a, &t), "T(H_A)");
            let b = fixture.start_successor("writer-b", &files, "b", &t, &seeded_probes(), bound)?;
            assert_eq!((b.epoch, &b.base, b.head.epoch), (epoch + 1, &h_a, epoch + 1));
            b.writer.wait_event(bound, "writer_archive_initial_base_published", |_| true)?;
            let b_dir = attempt_dir(&b.files, &lineage, epoch + 1, &b.attempt.nonce);
            let b_witnesses = (when_present(&b_dir.join("backup-state/state.json")), digest(&b_dir.join("receipt.json")));
            // Step 3: released, A's write finishes, and the cycle's ownership check fences A.
            control.release(&parked, soon(30))?;
            let fenced = fenced_by_the_transfer(&a, epoch)?;
            let failed = a.wait_event(soon(15), "cloud_backup_archive_failed", |_| true)?;
            assert_eq!(failed.fields["code"].as_str(), Some("writer_authority_unavailable"), "{}", failed.fields);
            assert!(fenced.seq < failed.seq, "the fence precedes the archive's failure");
            control.wait_parked(ParkTask::Shutdown, soon(15))?;
            // Under A's root only A's own backup-state changed, and its parked write finished.
            let changed = changes(&a_before, &file_digests(&files.image_root));
            assert!(changed.iter().all(|(name, _)| name.starts_with(&a_state)), "only A's backup-state changes: {changed:?}");
            assert!(changed.contains(&(a_state.join("state.json"), "changed")), "A's status write finished: {changed:?}");
            // Step 4: A's next PUT is refused after its ownership check; B is untouched.
            answered(&port, put_vector(TAIL, &TAIL_VECTOR), 503, Some("writer_authority_unavailable"), epoch)?;
            assert_eq!(fixture.show("show-released", &files)?, b.record, "exactly S_B(E+1, H_B; H_A)");
            assert_eq!((when_present(&b_dir.join("backup-state/state.json")), digest(&b_dir.join("receipt.json"))), b_witnesses, "B's state and receipt");
            assert!(b_witnesses.0.is_some(), "B's state was present once its initial-base cycle ended");
            assert_eq!(image_root::attempts(&b.files, &lineage, epoch + 1)?, std::slice::from_ref(&b.attempt), "R_B, and no Q_B");
            for (id, vector) in Seeded::records() {
                let get = answered(&b.port, RequestSpec::get(&format!("/v1/vectors/{id}")), 200, None, epoch + 1)?;
                assert_eq!(successor::check_record(&format!("B's seed record {id}"), &get, id, &vector), Ok(()));
            }
            // Step 5: A exits 1, and R_A stays with no Q_A.
            control.unpark(ParkTask::Monitor)?;
            control.unpark(ParkTask::Shutdown)?;
            let status = a.wait_exit(soon(30))?;
            assert_eq!(status.code(), Some(1), "{status:?}");
            let events = a.events_after_exit()?;
            for (name, count) in [("writer_fenced", 1), ("cloud_backup_archive_failed", 1)] {
                assert_eq!(named_count(&events, name), count, "{name}");
            }
            assert_eq!(image_root::attempts(&files, &lineage, epoch)?, [r_a], "R_A, and no Q_A");
            Ok(())
        });
    }
}

// 7. The registered tests.

s7_test! {
    fn registered_tests_match_the_static_expectation() {
        let mut expected = EXPECTED_TESTS.to_vec();
        expected.sort_unstable();
        assert_eq!(expected, EXPECTED_TESTS, "EXPECTED_TESTS stays sorted");
        assert_eq!(registered_tests(false), EXPECTED_TESTS, "every registered test is expected");
        assert_eq!(registered_tests(true), EXPECTED_TESTS, "every registered test is ignored");
        assert_eq!(EXPECTED_TESTS.len(), 97);
    }
}
