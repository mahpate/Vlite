//! DD-009 S7a: the two-process Azurite harness infrastructure and its
//! self-tests (coordinator decision 29, amending decision 22(g)).
//!
//! Scenario rows (B01-B11, C01, R01-R03, N01, F01-F02, A01-A02) are not here:
//! each lands only once its D0-D8 dependencies have landed. The real control
//! handshake (go, wait-attempt, continue) is S2d's (D2) and stays unwired;
//! only its frame parsing is tested, on synthetic frames.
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

use ha_disposable_writer::blob::{self, BlobClient, ContainerApi, ContainerPair};
use ha_disposable_writer::capability::{Capability, RunId};
use ha_disposable_writer::endpoint::{self, DEVELOPMENT_KEY, ENDPOINT_VAR, Emulator, KEY_VAR};
use ha_disposable_writer::evidence::SecretSet;
use ha_disposable_writer::fixture::{self, ArtifactDir, Fixture, FixtureOptions, Roster, run_case};
use ha_disposable_writer::frames::{
    self, AttemptExpectation, Frame, FrameReader, Ring, StdoutEvent, StdoutProtocol, Stream,
};
use ha_disposable_writer::http::{RequestCounter, RequestSpec};
use ha_disposable_writer::process::{Termination, WriterSpec};
use ha_disposable_writer::watchdog::Watchdog;
use ha_disposable_writer::{HarnessResult, Kind};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ffi::{CString, OsStr, OsString};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Every registered test of this target, sorted. A row lands by adding its
/// test here, so a cfg'd-out, renamed or unignored test fails the run.
const EXPECTED_TESTS: [&str; 32] = [
    "announced_attempt_parses_into_an_exact_site",
    "capability_file_is_create_new_0600_with_a_fresh_token_and_valid_run_id",
    "capability_file_is_removed_at_finish",
    "capability_token_never_reaches_argv_logs_or_artifacts",
    "cleanup_never_lists_or_deletes_unrelated_containers",
    "container_create_expects_201_and_cleanup_expects_202_or_404",
    "container_roster_is_persisted_before_the_second_create",
    "containers_are_a_fresh_dns_valid_pair_with_a_short_random_id",
    "control_ready_frames_parse_strictly",
    "control_ready_is_recognized_anywhere_in_stdout_once_per_child",
    "data_port_calls_are_serialized_and_request_ids_tracked",
    "drop_during_panic_neither_panics_nor_blocks",
    "endpoint_gate_accepts_the_configured_loopback_emulator",
    "endpoint_gate_reads_no_cloud_credentials",
    "endpoint_gate_refuses_a_non_development_account",
    "endpoint_gate_refuses_a_non_emulator_key",
    "endpoint_gate_refuses_a_non_loopback_endpoint",
    "endpoint_gate_refuses_an_absent_endpoint",
    "failure_retains_the_tree_outside_the_checkout_with_a_container_manifest",
    "forced_second_create_failure_cleans_up_the_first",
    "frame_reader_is_bounded_and_ring_reports_truncation",
    "guard_is_installed_immediately_after_spawn",
    "listening_frames_parse_and_validate_a_loopback_port",
    "outer_watchdog_terminates_and_reaps",
    "packaging_fails_closed_when_the_scan_cannot_be_demonstrated",
    "packaging_removes_capability_and_key_files",
    "reap_is_bounded_term_then_kill",
    "registered_tests_match_the_static_expectation",
    "secret_scan_demonstrably_runs_and_finds_planted_secrets",
    "spawns_the_real_server_as_a_plain_local_legacy_writer",
    "stdout_and_stderr_drain_on_separate_threads",
    "success_removes_only_the_owned_tree",
];

const CI_ENDPOINT: &str = "http://127.0.0.1:10000/devstoreaccount1";

macro_rules! s7_test {
    ($(#[$meta:meta])* fn $name:ident() $body:block) => {
        $(#[$meta])*
        #[test]
        #[ignore = "DD-009 S7 harness: Linux, loopback Azurite 3.38.0 in VLITE_AZURITE_BLOB_ENDPOINT; run with --ignored --test-threads=1"]
        fn $name() $body
    };
}

fn soon(seconds: u64) -> Instant {
    Instant::now() + Duration::from_secs(seconds)
}

/// True once `pid` is no longer an unreaped child of this process. A child
/// the harness failed to reap is killed and reaped here, so a failing
/// assertion leaks no process.
fn reaped(pid: u32) -> bool {
    let pid = pid as libc::pid_t;
    let mut status = 0;
    // SAFETY: WNOHANG never blocks; ECHILD means `pid` is not (or no longer)
    // an unreaped child of this process.
    let result = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    if result == -1 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD);
    }
    if result == 0 {
        // SAFETY: still an unreaped child of ours, so the PID is not reused.
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            libc::waitpid(pid, &mut status, 0);
        }
    }
    false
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
        assert!(!fixture::root_for("forced-second-create", pair.id()).exists());
        assert_eq!(client.delete(pair.coord(), soon(10)).unwrap(), 202);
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
            assert!(reaped(pid), "the guard installed at spawn killed and reaped the child before the error returned");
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
            assert!(reaped(pid));
            // A stopped child cannot act on TERM: the bounded grace ends in KILL.
            let mut stopped = fixture.spawn_writer("stopped", legacy(fixture, "stopped"))?;
            stopped.wait_listening(soon(30))?;
            let pid = stopped.pid();
            assert!(stopped.signal(libc::SIGSTOP)?);
            let started = Instant::now();
            match stopped.terminate(Duration::from_millis(1500), Duration::from_secs(10))? {
                Termination::AfterKill(status) => assert_eq!(status.signal(), Some(libc::SIGKILL)),
                other => panic!("a stopped child is killed after the TERM grace: {other:?}"),
            }
            assert!(started.elapsed() < Duration::from_secs(11));
            assert!(reaped(pid));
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
                .recv_timeout(Duration::from_secs(20))
                .expect("dropping a guard during a panic must not block");
            assert_eq!(message.as_deref(), Some("S7a deliberate panic while a process guard is live"));
            assert!(started.elapsed() < Duration::from_secs(20));
            thread.join().expect("the guard's drop did not panic while unwinding");
            assert!(reaped(pid));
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
            let watchdog = Watchdog::start("s7a-self-test", Instant::now() + Duration::from_secs(2))?;
            watchdog.watch(writer.cell())?;
            assert!(!watchdog.fired());
            let status = writer.wait_exit(soon(45)).expect("the watchdog ends the wedged wait");
            assert_eq!(status.signal(), Some(libc::SIGKILL));
            assert!(watchdog.wait_fired(soon(30)));
            let actions = watchdog.actions().join("\n");
            assert!(actions.contains(&format!("pid {pid}")) && actions.contains("KILL"), "{actions}");
            assert!(reaped(pid));
            Ok(())
        });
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

// 7. The registered tests.

s7_test! {
    fn registered_tests_match_the_static_expectation() {
        let list = |ignored: bool| -> Vec<String> {
            let mut command = Command::new(std::env::current_exe().unwrap());
            command.args(["--list", "--format", "terse"]);
            if ignored {
                command.arg("--ignored");
            }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{output:?}");
            let mut names: Vec<String> = String::from_utf8(output.stdout)
                .unwrap()
                .lines()
                .filter_map(|line| line.strip_suffix(": test").map(str::to_owned))
                .collect();
            names.sort();
            names
        };
        let mut expected = EXPECTED_TESTS.to_vec();
        expected.sort_unstable();
        assert_eq!(expected, EXPECTED_TESTS, "EXPECTED_TESTS stays sorted");
        assert_eq!(list(false), EXPECTED_TESTS, "every registered test is expected");
        assert_eq!(list(true), EXPECTED_TESTS, "every registered test is ignored");
        assert_eq!(EXPECTED_TESTS.len(), 32);
    }
}
