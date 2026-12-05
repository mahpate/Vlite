use super::control::{Config, Control, Task, new_attempt_nonce};
use super::{Barrier, Site, reach};
use crate::server::authority::{AuthorityStore, HeadRef};
use crate::server::cloud_backup::fake::{Fault, Memory, Op};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Arc, mpsc};
use std::time::Duration;

#[path = "../../../../tests/support/ha_control/mod.rs"]
mod client;

const WAIT: Duration = Duration::from_secs(3);

fn fixture() -> (Arc<Control>, Site) {
    let control = Arc::new(
        Control::bind(Config {
            run: "hook-tests".into(),
            token: [0xab; 32],
            timeout: WAIT,
        })
        .unwrap(),
    );
    let site = Site {
        tenant: "scope".into(),
        attempt: new_attempt_nonce().unwrap(),
        epoch: 1,
        request: None,
    };
    (control, site)
}

fn wire(site: &Site) -> Value {
    json!({"tenant":site.tenant,"attempt":site.attempt,"epoch":site.epoch,"request":site.request})
}

fn request(control: &Control, command: Value) -> Result<Value, String> {
    let mut envelope = command;
    envelope["run"] = json!("hook-tests");
    envelope["token"] = json!("ab".repeat(32));
    envelope["id"] = json!(1);
    raw(control, envelope)
}

fn raw(control: &Control, envelope: Value) -> Result<Value, String> {
    let mut stream = TcpStream::connect_timeout(&control.address(), WAIT).unwrap();
    stream
        .set_read_timeout(Some(WAIT + Duration::from_secs(2)))
        .unwrap();
    writeln!(stream, "{envelope}").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    if let Some(data) = line.strip_prefix("OK ") {
        Ok(serde_json::from_str(data).unwrap())
    } else {
        Err(line)
    }
}

fn activate(control: &Arc<Control>, site: &Site) {
    request(control, json!({"op":"go"})).unwrap();
    std::thread::scope(|scope| {
        let announced = scope.spawn(|| control.announce_attempt(site));
        let seen = request(control, json!({"op":"wait-attempt","timeout_ms":1000})).unwrap();
        assert_eq!(seen, wire(site));
        request(control, json!({"op":"continue","site":wire(site)})).unwrap();
        announced.join().unwrap().unwrap();
    });
}

#[cfg(not(feature = "ha-fault-barriers"))]
#[test]
fn ordinary_builds_do_not_know_inject_storage_full() {
    let (control, site) = fixture();
    activate(&control, &site);
    let error = request(
        &control,
        json!({"op":"inject-storage-full","site":wire(&site),
            "phase":"replay-write","occurrence":1}),
    )
    .unwrap_err();
    assert!(error.contains("unknown variant"), "{error}");
}

#[cfg(feature = "ha-fault-barriers")]
#[test]
fn inject_storage_full_is_one_shot_and_attempt_scoped() {
    use crate::server::cloud_backup::inject::{self, Phase};

    // Capture the real transport's journal without a process-global stderr hook.
    if std::env::var_os("VLITE_INJECT_CONTROL_TEST_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "server::writer_authority::barrier::control_tests::inject_storage_full_is_one_shot_and_attempt_scoped", "--nocapture"])
            .env("VLITE_INJECT_CONTROL_TEST_CHILD", "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let events: Vec<Value> = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| {
                matches!(
                    event["event"].as_str(),
                    Some("storage_full_armed" | "storage_full_consumed")
                )
            })
            .collect();
        assert_eq!(events.len(), 2, "{stderr}");
        for (event, name) in events
            .iter()
            .zip(["storage_full_armed", "storage_full_consumed"])
        {
            assert_eq!(event["event"], name);
            assert_eq!(event["id"], 1);
            assert_eq!(event["run"], "hook-tests");
            assert_eq!(
                event["detail"],
                json!({"phase":"replay-write","occurrence":1})
            );
            assert!(event["site"]["attempt"].as_str().is_some());
        }
        assert_eq!(events[0]["site"], events[1]["site"]);
        return;
    }

    let (control, site) = fixture();
    activate(&control, &site);
    let op = |phase: &str, occurrence: u64| json!({"op":"inject-storage-full","site":wire(&site),"phase":phase,"occurrence":occurrence});
    let error = request(&control, op("replay-write", 1)).unwrap_err();
    assert!(error.starts_with("ERR storage_full_mismatch "), "{error}");
    let dir = tempfile::tempdir().unwrap();
    let staged = dir.path().join("download");
    inject::register(&site.attempt, &staged).unwrap();
    let error = request(&control, op("replay-write", 0)).unwrap_err();
    assert!(error.starts_with("ERR storage_full_invalid "), "{error}");
    request(&control, op("replay-write", 1)).unwrap();
    let error = request(&control, op("download-write", 1)).unwrap_err();
    assert!(error.starts_with("ERR conflict "), "one-shot: {error}");
    let full = inject::write(&staged.join("database.vlite"), Phase::ReplayWrite).unwrap_err();
    assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
    inject::write(&staged.join("database.vlite"), Phase::ReplayWrite).unwrap();
    assert_eq!(inject::close(&site.attempt), 0);
}

#[cfg(feature = "ha-fault-barriers")]
#[test]
fn inject_storage_full_refuses_request_scoped_and_unannounced_sites() {
    use crate::server::cloud_backup::inject::{self, Phase};

    let (control, site) = fixture();
    let op = |site: &Site| json!({"op":"inject-storage-full","site":wire(site),"phase":"download-write","occurrence":1});
    let error = request(&control, op(&site)).unwrap_err();
    assert!(error.starts_with("ERR not_started "), "{error}");
    activate(&control, &site);
    let dir = tempfile::tempdir().unwrap();
    inject::register(&site.attempt, dir.path()).unwrap();
    let request_site = Site {
        request: Some("request".into()),
        ..site.clone()
    };
    let error = request(&control, op(&request_site)).unwrap_err();
    assert!(error.starts_with("ERR site_invalid "), "{error}");
    let foreign = Site {
        attempt: new_attempt_nonce().unwrap(),
        ..site.clone()
    };
    let error = request(&control, op(&foreign)).unwrap_err();
    assert!(error.starts_with("ERR attempt_mismatch "), "{error}");
    request(&control, op(&site)).unwrap();
    let full = inject::write(&dir.path().join("database.vlite"), Phase::DownloadWrite).unwrap_err();
    assert_eq!(full.kind(), std::io::ErrorKind::StorageFull);
    assert_eq!(inject::close(&site.attempt), 0);
}

#[cfg(feature = "ha-fault-barriers")]
#[test]
fn inject_storage_full_preserves_seam_conflict_and_late_error_codes() {
    use crate::server::cloud_backup::inject::{self, Phase};

    for late in [false, true] {
        let (control, site) = fixture();
        activate(&control, &site);
        let dir = tempfile::tempdir().unwrap();
        inject::register(&site.attempt, dir.path()).unwrap();
        let code = if late {
            assert_eq!(inject::close(&site.attempt), 0);
            "storage_full_late"
        } else {
            inject::arm(dir.path(), Phase::ReplayWrite, 1).unwrap();
            "storage_full_conflict"
        };
        let op = json!({"op":"inject-storage-full","site":wire(&site),
            "phase":"replay-write","occurrence":1});
        let error = request(&control, op).unwrap_err();
        assert!(error.starts_with(&format!("ERR {code} ")), "{error}");
        if !late {
            assert!(inject::disarm(dir.path(), Phase::ReplayWrite));
            request(
                &control,
                json!({"op":"inject-storage-full","site":wire(&site),
                    "phase":"replay-write","occurrence":1}),
            )
            .unwrap();
            assert_eq!(inject::close(&site.attempt), 1);
        }
    }
}

#[test]
fn incomplete_frame_read_timeout_has_timeout_error_code() {
    let control = Control::bind(Config {
        run: "hook-tests".into(),
        token: [0xab; 32],
        timeout: Duration::from_millis(100),
    })
    .unwrap();
    let mut stream = TcpStream::connect_timeout(&control.address(), WAIT).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.write_all(b"{").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert!(line.starts_with("ERR timeout "), "{line}");
}

#[test]
fn bad_token_and_foreign_run_are_refused() {
    let (control, _) = fixture();
    let bad = raw(
        &control,
        json!({"op":"go","run":"hook-tests","token":"ac".repeat(32),"id":7}),
    )
    .unwrap_err();
    assert!(bad.contains("unauthorized"), "{bad}");
    let foreign = raw(
        &control,
        json!({"op":"go","run":"other-run","token":"ab".repeat(32),"id":8}),
    )
    .unwrap_err();
    assert!(foreign.contains("run_mismatch"), "{foreign}");
    assert!(control.wait_go(Duration::from_millis(10)).is_err());
    assert!(request(&control, json!({"op":"go"})).is_err());
    let (control, _) = fixture();
    request(&control, json!({"op":"go"})).unwrap();
    control.wait_go(WAIT).unwrap();
}

#[test]
fn std_client_uses_the_same_protocol_and_typed_remote_errors() {
    let (control, site) = fixture();
    let client = client::Client::new(
        control.address().port(),
        "hook-tests".into(),
        "ab".repeat(32),
        WAIT,
    )
    .unwrap();
    client.go().unwrap();
    assert!(matches!(client.go(), Err(client::Error::Remote { code, .. }) if code == "conflict"));
    std::thread::scope(|scope| {
        let announced = scope.spawn(|| control.announce_attempt(&site));
        let seen: Value = serde_json::from_str(&client.wait_attempt(1000).unwrap()).unwrap();
        assert_eq!(seen, wire(&site));
        let site = client::Site {
            tenant: site.tenant.clone(),
            attempt: site.attempt.clone(),
            epoch: site.epoch,
            request: None,
        };
        client.arm(&site, "during-restore-replay", 1).unwrap();
        client.continue_attempt(&site).unwrap();
        announced.join().unwrap().unwrap();
        client.disarm(&site, "during-restore-replay").unwrap();
        client.archive_trigger(&site).unwrap();
        client.park("monitor").unwrap();
        client.unpark("monitor").unwrap();
    });
}

#[test]
fn startup_without_env_is_disabled_in_a_fresh_process() {
    if std::env::var_os("VLITE_CONTROL_TEST_CHILD").is_some() {
        assert!(super::control::start().unwrap().is_none());
        assert!(super::control::active().is_none());
        let (_, site) = fixture();
        super::control::announce_attempt(&site).unwrap();
        return;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "server::writer_authority::barrier::control_tests::startup_without_env_is_disabled_in_a_fresh_process", "--nocapture"])
        .env("VLITE_CONTROL_TEST_CHILD", "1")
        .env_remove("VLITE_HA_CONTROL")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn go_and_continue_gate_startup_and_only_announced_nonce_can_be_armed() {
    let (control, site) = fixture();
    assert!(request(&control, json!({"op":"archive-trigger","site":wire(&site)})).is_err());
    request(&control, json!({"op":"go"})).unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| tx.send(control.announce_attempt(&site)).unwrap());
        let seen = request(&control, json!({"op":"wait-attempt","timeout_ms":1000})).unwrap();
        assert_eq!(seen["attempt"], site.attempt);
        assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
        let foreign = Site {
            attempt: new_attempt_nonce().unwrap(),
            ..site.clone()
        };
        assert!(
            request(
                &control,
                json!({"op":"arm","site":wire(&foreign),"barrier":"before-head-cas","occurrence":1})
            )
            .is_err()
        );
        request(&control, json!({"op":"continue","site":wire(&site)})).unwrap();
        rx.recv_timeout(WAIT).unwrap().unwrap();
    });
}

#[test]
fn arm_arrive_release_resume_order_and_double_arm_conflict() {
    let (control, site) = fixture();
    activate(&control, &site);
    let arm = json!({"op":"arm","site":wire(&site),"barrier":"before-head-cas","occurrence":1});
    request(&control, arm.clone()).unwrap();
    assert!(request(&control, arm).unwrap_err().contains("conflict"));
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            reach(Barrier::BeforeHeadCas, &site);
            tx.send(()).unwrap();
        });
        request(
            &control,
            json!({"op":"wait-arrival","site":wire(&site),"barrier":"before-head-cas","timeout_ms":1000}),
        )
        .unwrap();
        assert!(rx.try_recv().is_err());
        request(
            &control,
            json!({"op":"release","site":wire(&site),"barrier":"before-head-cas","timeout_ms":1000}),
        )
        .unwrap();
        rx.recv_timeout(WAIT).unwrap();
    });
}

#[test]
fn bounded_waits_and_disarm_cleanup() {
    let (control, site) = fixture();
    request(&control, json!({"op":"go"})).unwrap();
    assert!(request(&control, json!({"op":"wait-attempt","timeout_ms":10})).is_err());
    assert!(control.announce_attempt(&site).is_err());
    request(&control, json!({"op":"continue","site":wire(&site)})).unwrap_err();
    let (control, site) = fixture();
    activate(&control, &site);
    request(
        &control,
        json!({"op":"arm","site":wire(&site),"barrier":"before-local-flush","occurrence":1}),
    )
    .unwrap();
    assert!(request(
        &control,
        json!({"op":"wait-arrival","site":wire(&site),"barrier":"before-local-flush","timeout_ms":10})
    )
    .is_err());
    request(
        &control,
        json!({"op":"disarm","site":wire(&site),"barrier":"before-local-flush"}),
    )
    .unwrap();
    reach(Barrier::BeforeLocalFlush, &site);
}

#[test]
fn archive_signal_is_consumed_once_and_task_parking_only_delays() {
    let (control, site) = fixture();
    activate(&control, &site);
    assert!(!control.consume_archive_trigger(&site).unwrap());
    request(&control, json!({"op":"archive-trigger","site":wire(&site)})).unwrap();
    assert!(control.consume_archive_trigger(&site).unwrap());
    assert!(!control.consume_archive_trigger(&site).unwrap());
    for (name, task) in [("monitor", Task::Monitor), ("shutdown", Task::Shutdown)] {
        request(&control, json!({"op":"park","task":name})).unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| tx.send(control.park_point(task)).unwrap());
            assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
            request(&control, json!({"op":"unpark","task":name})).unwrap();
            rx.recv_timeout(WAIT).unwrap().unwrap();
        });
    }
}

#[test]
fn transfer_timeout_disarms_owned_barriers_without_drop() {
    if assert_failure_path_journal(
        "transfer_timeout_disarms_owned_barriers_without_drop",
        "transfer",
    ) {
        return;
    }
    let (control, site) = short_timeout_fixture();
    let memory = Arc::new(Memory::default());
    let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-disarm/".into()));
    let observed = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    control.attach_authority(&site, store).unwrap();
    let (resume, paused) = mpsc::sync_channel(1);
    let (entered, blocked) = mpsc::sync_channel(1);
    memory.hook(Op::Put, "authority.json", move || {
        entered.send(()).unwrap();
        paused.recv_timeout(WAIT * 3).unwrap();
    });
    assert_failure_path_disarms(
        &control,
        &site,
        || {
            let error = request(
                &control,
                json!({"op":"prepare-transfer","site":wire(&site),
                    "expected_epoch":1,"expected_revision":observed.record.revision,
                    "expected_etag":observed.etag}),
            )
            .unwrap_err();
            blocked.recv_timeout(WAIT).unwrap();
            assert!(error.starts_with("ERR transfer_unresolved "), "{error}");
        },
        || resume.send(()).unwrap(),
    );
}

/// A CAS whose outcome is unknown (its answer lost and its own record not
/// read back) is `transfer_unresolved`, never the definite `authority_cas`,
/// and fails the run like the timeout path: its owned barriers are disarmed
/// and the gate closes. One write, never retried.
#[test]
fn transfer_unknown_cas_is_unresolved_and_disarms_owned_barriers_without_drop() {
    if assert_failure_path_journal(
        "transfer_unknown_cas_is_unresolved_and_disarms_owned_barriers_without_drop",
        "transfer",
    ) {
        return;
    }
    let (control, site) = short_timeout_fixture();
    let memory = Arc::new(Memory::default());
    let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-unknown/".into()));
    let observed = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    control.attach_authority(&site, store.clone()).unwrap();
    // Sent and not applied, its answer lost: the record reads back unchanged.
    memory.fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert_failure_path_disarms(
        &control,
        &site,
        || {
            let error = request(
                &control,
                json!({"op":"prepare-transfer","site":wire(&site),
                    "expected_epoch":1,"expected_revision":observed.record.revision,
                    "expected_etag":observed.etag}),
            )
            .unwrap_err();
            assert!(error.starts_with("ERR transfer_unresolved "), "{error}");
        },
        || {},
    );
    assert_eq!(store.read().unwrap(), observed);
}

#[test]
fn listener_error_disarms_owned_barriers_without_drop() {
    if assert_failure_path_journal(
        "listener_error_disarms_owned_barriers_without_drop",
        "listener",
    ) {
        return;
    }
    let (control, site) = short_timeout_fixture();
    assert_failure_path_disarms(
        &control,
        &site,
        || control.listener_error(std::io::Error::other("injected accept failure")),
        || {},
    );
}

fn short_timeout_fixture() -> (Arc<Control>, Site) {
    let control = Arc::new(
        Control::bind(Config {
            run: "hook-tests".into(),
            token: [0xab; 32],
            // The transfer wait and request-frame read share this bound.
            timeout: Duration::from_secs(2),
        })
        .unwrap(),
    );
    let site = Site {
        tenant: "scope".into(),
        attempt: new_attempt_nonce().unwrap(),
        epoch: 1,
        request: None,
    };
    request(&control, json!({"op":"go"})).unwrap();
    std::thread::scope(|scope| {
        let announced = scope.spawn(|| control.announce_attempt(&site));
        request(&control, json!({"op":"wait-attempt","timeout_ms":250})).unwrap();
        request(&control, json!({"op":"continue","site":wire(&site)})).unwrap();
        announced.join().unwrap().unwrap();
    });
    (control, site)
}

fn assert_failure_path_disarms(
    control: &Control,
    site: &Site,
    fail: impl FnOnce(),
    cleanup: impl FnOnce(),
) {
    let barrier = Barrier::BeforeBackupStateWrite;
    request(
        control,
        json!({"op":"arm","site":wire(site),"barrier":barrier.name(),"occurrence":1}),
    )
    .unwrap();
    let (tx, resumed) = mpsc::channel();
    let writer = std::thread::spawn({
        let site = site.clone();
        move || {
            reach(barrier, &site);
            tx.send(()).unwrap();
        }
    });
    request(
        control,
        json!({"op":"wait-arrival","site":wire(site),"barrier":barrier.name(),"timeout_ms":250}),
    )
    .unwrap();
    assert!(resumed.try_recv().is_err());
    fail();
    let returned = resumed.recv_timeout(WAIT);
    // A late transfer must not be needed to wake the writer.
    cleanup();
    // Clean up on RED before asserting, without dropping the control.
    super::disarm("hook-tests", barrier, site);
    writer.join().unwrap();
    assert!(returned.is_ok(), "failure left its writer parked");
    for command in [
        json!({"op":"arm","site":wire(site),"barrier":barrier.name(),"occurrence":1}),
        json!({"op":"release","site":wire(site),"barrier":barrier.name(),"timeout_ms":250}),
        json!({"op":"disarm","site":wire(site),"barrier":barrier.name()}),
    ] {
        let error = request(control, command).unwrap_err();
        assert!(error.starts_with("ERR not_started "), "{error}");
    }
    assert!(control.park_point(Task::Monitor).is_err());
}

fn assert_failure_path_journal(test: &str, path: &str) -> bool {
    if std::env::var_os("VLITE_CONTROL_DISARM_PATH_TEST_CHILD").is_some() {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("server::writer_authority::barrier::control_tests::{test}"),
            "--nocapture",
        ])
        .env("VLITE_CONTROL_DISARM_PATH_TEST_CHILD", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let events: Vec<Value> = stderr
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["schema"] == "vlite.ha-control/1")
        .collect();
    let disarmed: Vec<_> = events
        .iter()
        .enumerate()
        .filter(|(_, event)| event["event"] == "owned_barriers_disarmed")
        .collect();
    assert_eq!(disarmed.len(), 1, "{stderr}");
    let (disarm_index, event) = disarmed[0];
    assert_eq!(event["run"], "hook-tests");
    assert_eq!(event["detail"], json!({"count":1}));
    let index = |name, code| {
        events
            .iter()
            .position(|event| event["event"] == name && event["detail"]["code"] == code)
            .unwrap_or_else(|| panic!("missing {name}/{code}: {stderr}"))
    };
    if path == "listener" {
        assert!(index("listener_error", Value::Null) < disarm_index);
        let listener = &events[index("listener_error", Value::Null)];
        assert_eq!(listener["detail"], "injected accept failure");
    } else {
        assert!(index("transfer_intent", Value::Null) < index("transfer_observed", Value::Null));
        // ha-control-transfer emits intent/observed in order, but its read or
        // scheduling can outlast ha-control-request's recv_timeout. The state
        // lock serializes journal lines, not those threads: F3b requires disarm
        // before reporting transfer_unresolved, not after an observation.
        assert!(disarm_index < index("command_completed", json!("transfer_unresolved")));
        assert!(
            index("command_completed", json!("transfer_unresolved"))
                < index("request_error", json!("transfer_unresolved"))
        );
    }
    true
}

#[test]
fn failure_disarms_owned_barriers_once_without_drop_and_preserves_foreign_run() {
    if std::env::var_os("VLITE_CONTROL_FAILURE_TEST_CHILD").is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "server::writer_authority::barrier::control_tests::failure_disarms_owned_barriers_once_without_drop_and_preserves_foreign_run", "--nocapture"])
            .env("VLITE_CONTROL_FAILURE_TEST_CHILD", "1")
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let events: Vec<Value> = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["schema"] == "vlite.ha-control/1")
            .collect();
        let disarmed: Vec<_> = events
            .iter()
            .filter(|event| event["event"] == "owned_barriers_disarmed")
            .collect();
        assert_eq!(disarmed.len(), 1, "{stderr}");
        assert_eq!(disarmed[0]["run"], "hook-tests");
        assert_eq!(disarmed[0]["detail"], json!({"count":1}));
        assert_eq!(
            events
                .iter()
                .filter(|event| {
                    event["event"] == "park_point_completed" && event["detail"]["ok"] == false
                })
                .count(),
            2,
            "{stderr}"
        );
        return;
    }

    let control = Arc::new(
        Control::bind(Config {
            run: "hook-tests".into(),
            token: [0xab; 32],
            timeout: Duration::from_millis(250),
        })
        .unwrap(),
    );
    let site = Site {
        tenant: "scope".into(),
        attempt: new_attempt_nonce().unwrap(),
        epoch: 1,
        request: None,
    };
    request(&control, json!({"op":"go"})).unwrap();
    std::thread::scope(|scope| {
        let announced = scope.spawn(|| control.announce_attempt(&site));
        request(&control, json!({"op":"wait-attempt","timeout_ms":250})).unwrap();
        request(&control, json!({"op":"continue","site":wire(&site)})).unwrap();
        announced.join().unwrap().unwrap();
    });
    let barrier = Barrier::BeforeBackupStateWrite;
    request(
        &control,
        json!({"op":"arm","site":wire(&site),"barrier":barrier.name(),"occurrence":1}),
    )
    .unwrap();
    let foreign_barrier = Barrier::BeforeLocalFlush;
    super::arm("foreign-run", foreign_barrier, site.clone(), 1).unwrap();
    let spawn_writer = |barrier| {
        let (tx, rx) = mpsc::channel();
        let site = site.clone();
        let writer = std::thread::spawn(move || {
            reach(barrier, &site);
            tx.send(()).unwrap();
        });
        (writer, rx)
    };
    let (writer, resumed) = spawn_writer(barrier);
    let (foreign_writer, foreign_resumed) = spawn_writer(foreign_barrier);
    request(
        &control,
        json!({"op":"wait-arrival","site":wire(&site),"barrier":barrier.name(),"timeout_ms":250}),
    )
    .unwrap();
    super::wait_arrival("foreign-run", foreign_barrier, &site, WAIT).unwrap();
    request(&control, json!({"op":"park","task":"monitor"})).unwrap();
    let failure = control.park_point(Task::Monitor).unwrap_err();
    assert!(failure.to_string().starts_with("timeout:"), "{failure}");
    let returned = resumed.recv_timeout(WAIT);
    // Clean up even on RED, without relying on Control::drop to wake the writer.
    super::disarm("hook-tests", barrier, &site);
    writer.join().unwrap();
    if returned.is_err() {
        super::disarm("foreign-run", foreign_barrier, &site);
        foreign_writer.join().unwrap();
        panic!("failed control left its writer parked");
    }
    assert!(foreign_resumed.try_recv().is_err());

    // A second failure must not disarm an entry the control no longer owns.
    super::arm("hook-tests", barrier, site.clone(), 1).unwrap();
    let (writer, resumed) = spawn_writer(barrier);
    super::wait_arrival("hook-tests", barrier, &site, WAIT).unwrap();
    assert!(control.park_point(Task::Monitor).is_err());
    let still_parked = resumed.try_recv().is_err();
    let refusals: Vec<_> = [
        json!({"op":"arm","site":wire(&site),"barrier":barrier.name(),"occurrence":1}),
        json!({"op":"release","site":wire(&site),"barrier":barrier.name(),"timeout_ms":250}),
        json!({"op":"disarm","site":wire(&site),"barrier":barrier.name()}),
    ]
    .into_iter()
    .map(|command| request(&control, command))
    .collect();
    let foreign_still_parked = foreign_resumed.try_recv().is_err();
    let owned_removed = super::disarm("hook-tests", barrier, &site);
    let foreign_removed = super::disarm("foreign-run", foreign_barrier, &site);
    writer.join().unwrap();
    foreign_writer.join().unwrap();
    assert!(still_parked, "a second failure disarmed another entry");
    for refusal in refusals {
        let error = refusal.unwrap_err();
        assert!(error.starts_with("ERR not_started "), "{error}");
    }
    assert!(owned_removed);
    assert!(foreign_still_parked && foreign_removed);
    assert_eq!(Arc::strong_count(&control), 1);
    drop(control);
}

#[test]
fn parking_timeout_fails_closed_and_drop_disarms_owned_barriers() {
    let control = Control::bind(Config {
        run: "hook-tests".into(),
        token: [0xab; 32],
        // Frame reads and parking share this bound; allow request setup under load.
        timeout: Duration::from_secs(2),
    })
    .unwrap();
    request(&control, json!({"op":"go"})).unwrap();
    request(&control, json!({"op":"park","task":"shutdown"})).unwrap();
    let error = control.park_point(Task::Shutdown).unwrap_err();
    assert!(error.to_string().starts_with("timeout:"), "{error}");
    assert!(request(&control, json!({"op":"unpark","task":"shutdown"})).is_err());
    let (control, site) = fixture();
    activate(&control, &site);
    request(
        &control,
        json!({"op":"arm","site":wire(&site),"barrier":"before-backup-state-write","occurrence":1}),
    )
    .unwrap();
    let (tx, rx) = mpsc::channel();
    let writer = std::thread::spawn({
        let site = site.clone();
        move || {
            reach(Barrier::BeforeBackupStateWrite, &site);
            tx.send(()).unwrap();
        }
    });
    request(
        &control,
        json!({"op":"wait-arrival","site":wire(&site),
        "barrier":"before-backup-state-write","timeout_ms":1000}),
    )
    .unwrap();
    drop(control);
    rx.recv_timeout(WAIT).unwrap();
    writer.join().unwrap();
}

#[test]
fn malformed_frames_and_invalid_bounds_are_rejected() {
    let (control, site) = fixture();
    activate(&control, &site);
    for timeout_ms in [0, 3001, u64::MAX] {
        assert!(
            request(
                &control,
                json!({"op":"wait-attempt","timeout_ms":timeout_ms})
            )
            .unwrap_err()
            .contains("invalid_timeout")
        );
    }
    assert!(
        request(
            &control,
            json!({"op":"arm","site":wire(&site),
        "barrier":"before-head-CAS","occurrence":1})
        )
        .unwrap_err()
        .contains("unknown_barrier")
    );
    let mut stream = TcpStream::connect_timeout(&control.address(), WAIT).unwrap();
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.write_all(b"not-json\n").unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    assert!(line.starts_with("ERR protocol "), "{line}");
}

#[cfg(unix)]
#[test]
fn capability_file_requires_owned_regular_0600_json_and_no_symlink() {
    use super::control::ConfigFile;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("control.json");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    write!(
        file,
        "{}",
        json!({"run":"hook-tests","token":"ab".repeat(32)})
    )
    .unwrap();
    assert!(ConfigFile::read(&path).is_ok());
    let link = temp.path().join("link.json");
    symlink(&path, &link).unwrap();
    assert!(ConfigFile::read(&link).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(ConfigFile::read(&path).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::write(&path, r#"{"run":"hook-tests","token":"short"}"#).unwrap();
    assert!(ConfigFile::read(&path).is_err());
}

#[cfg(not(unix))]
#[test]
fn capability_file_fails_closed_when_0600_cannot_be_verified() {
    assert!(super::control::ConfigFile::read(std::path::Path::new("not-opened")).is_err());
}

#[test]
fn prepare_transfer_uses_real_cas_and_records_readback() {
    let (control, site) = fixture();
    activate(&control, &site);
    let memory = Arc::new(Memory::default());
    let store = Arc::new(AuthorityStore::new(memory.clone(), "hook/".into()));
    let initial = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    let (claim, claimed) = store.claim(&initial, 42).unwrap();
    let served = store
        .advance_head(
            &claim,
            &claimed,
            HeadRef {
                epoch: 1,
                set_id: "20261118T000000Z-0123456789abcdef".into(),
                manifest_sha256: "a".repeat(64),
                index_sha256: None,
                sequence: 10,
                chain_sha256: "c".repeat(64),
            },
        )
        .unwrap();
    control.attach_authority(&site, store.clone()).unwrap();
    memory.fault(Op::Put, "authority.json", Fault::After, 0, 1);
    let command = json!({"op":"prepare-transfer","site":wire(&site),
        "expected_epoch":1,"expected_revision":served.record.revision,"expected_etag":served.etag});
    let result = request(&control, command.clone()).unwrap();
    assert_eq!(result["cas"]["record"]["epoch"], 2);
    assert_eq!(
        result["readback"]["record"]["base"],
        json!(served.record.head)
    );
    assert_eq!(result["cas"], result["readback"]);
    let readback = store.read().unwrap();
    assert_eq!(readback.record.epoch, 2);
    assert!(readback.record.writer_id.is_none());
    assert!(readback.record.head.is_none());
    assert!(request(&control, command).is_err());
    assert_eq!(store.read().unwrap(), readback);
}

#[test]
fn prepare_transfer_reports_cas_loss_and_changed_readback_without_retry() {
    for change_after_cas in [false, true] {
        let (control, site) = fixture();
        activate(&control, &site);
        let memory = Arc::new(Memory::default());
        let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-race/".into()));
        let observed = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        control.attach_authority(&site, store.clone()).unwrap();
        let competing = store.clone();
        let advance = move || {
            let current = competing.read().unwrap();
            competing
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
        };
        if change_after_cas {
            memory.hook_nth(2, advance);
        } else {
            memory.hook(Op::Put, "authority.json", advance);
        }
        let error = request(
            &control,
            json!({"op":"prepare-transfer","site":wire(&site),
            "expected_epoch":1,"expected_revision":observed.record.revision,
            "expected_etag":observed.etag}),
        )
        .unwrap_err();
        assert!(
            error.contains(if change_after_cas {
                "readback_changed"
            } else {
                "authority_cas"
            }),
            "{error}"
        );
        assert_eq!(
            store.read().unwrap().record.epoch,
            if change_after_cas { 3 } else { 2 }
        );
    }
}

#[test]
fn prepare_transfer_timeout_is_unresolved_and_never_retried() {
    let (control, site) = fixture();
    activate(&control, &site);
    let memory = Arc::new(Memory::default());
    let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-timeout/".into()));
    let observed = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    control.attach_authority(&site, store.clone()).unwrap();
    let (resume, paused) = mpsc::sync_channel(1);
    memory.hook(Op::Put, "authority.json", move || {
        paused.recv_timeout(WAIT * 3).unwrap();
    });
    let command = json!({"op":"prepare-transfer","site":wire(&site),
        "expected_epoch":1,"expected_revision":observed.record.revision,
        "expected_etag":observed.etag});
    let error = request(&control, command.clone()).unwrap_err();
    // Release the fake store even when the assertion below fails.
    resume.send(()).unwrap();
    assert!(error.contains("transfer_unresolved"), "{error}");
    assert!(request(&control, command).is_err());
    let deadline = std::time::Instant::now() + WAIT;
    while store.read().unwrap().record.epoch == 1 {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(store.read().unwrap().record.epoch, 2);
}

/// The control's own site checks (its `admits`): an expectation for another
/// epoch than the site's, or a record of another tenant, is
/// `authority_mismatch` before any write, even when the record is exactly the
/// expected one.
#[test]
fn prepare_transfer_refuses_a_site_mismatch_before_any_write() {
    for case in ["epoch", "tenant"] {
        let (control, site) = fixture();
        activate(&control, &site);
        let memory = Arc::new(Memory::default());
        let store = Arc::new(AuthorityStore::new(memory.clone(), "hook-site/".into()));
        let scope = if case == "tenant" {
            "another-scope"
        } else {
            "scope"
        };
        let mut observed = store
            .create("installation", scope, "0123456789abcdef")
            .unwrap();
        if case == "epoch" {
            // The record is at E=2, as expected; the site is at E=1.
            observed = store
                .prepare_transfer(&observed, 1, &observed.record.revision)
                .unwrap();
        }
        control.attach_authority(&site, store.clone()).unwrap();
        let before = memory.raw("hook-site/authority.json");
        let error = request(
            &control,
            json!({"op":"prepare-transfer","site":wire(&site),
            "expected_epoch":observed.record.epoch,"expected_revision":observed.record.revision,
            "expected_etag":observed.etag}),
        )
        .unwrap_err();
        assert!(error.contains("authority_mismatch"), "{case}: {error}");
        assert_eq!(memory.raw("hook-site/authority.json"), before, "{case}");
    }
}

#[test]
fn ordinary_build_has_no_control_module_and_does_not_evaluate_lazy_site() {
    let temp = tempfile::tempdir().unwrap();
    let barrier = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/server/writer_authority/barrier.rs");
    let source = temp.path().join("boundary.rs");
    let exe = temp.path().join("boundary.exe");
    let prefix = format!("mod server {{ #[path = {barrier:?}] pub mod barrier; pub fn run() {{");
    std::fs::write(
        &source,
        format!("{prefix} barrier::reach_with(barrier::Barrier::BeforeHeadCas, || panic!(\"evaluated\")); }} }} fn main() {{ server::run(); }}"),
    )
    .unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(&rustc)
        .arg("--edition=2024")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(std::process::Command::new(&exe).status().unwrap().success());
    std::fs::write(
        &source,
        format!("{prefix} let _ = barrier::control::start(); }} }} fn main() {{ server::run(); }}"),
    )
    .unwrap();
    let output = std::process::Command::new(rustc)
        .arg("--edition=2024")
        .arg(&source)
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not find `control`"));
}
