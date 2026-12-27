use super::*;
use crate::server::{
    authority::WriterProfile,
    backup_policy::Admitted,
    cloud_backup::{Sets, Target},
    failover::Loss,
};
use seed::custody::first_writer::{Admission, Outcome, Request, capacity};

mod activation;
mod dedicated;

#[test]
fn bootstrap_writer_is_an_explicit_file_only_operator_command() {
    let dir = seed_tests::private_dir();
    let file = dir.path().join("request.json");
    fs::write(&file, b"{}").unwrap();
    let op = Operations::operation_id("admin_token", "contoso");
    let args = [
        "bootstrap-writer",
        "--operation",
        &op,
        "--request-file",
        file.to_str().unwrap(),
        "--target-file",
        "control.json",
        "--object",
        "state.json",
        "--admin-dir",
        dir.path().to_str().unwrap(),
    ]
    .map(OsString::from);
    assert!(parse_command(&args).is_ok());
    for flag in [
        "--authority-target-file",
        "--aca-job",
        "--shared-key-file",
        "--deployment",
    ] {
        let mut extra = args.to_vec();
        extra.extend([OsString::from(flag), OsString::from("other")]);
        assert!(parse_command(&extra).is_err());
    }
    assert!(parse_command(&args[0..3]).is_err());
    let mut bad = args.clone();
    bad[2] = "not-an-operation".into();
    assert!(parse_command(&bad).is_err());
    assert!(USAGE.contains("| bootstrap-writer --operation <id> --request-file <file> |"));
}

#[test]
fn bootstrap_writer_never_promotes_emulator_or_ambient_control_to_managed_access() {
    let dir = seed_tests::private_dir();
    let source = control_state::Source {
        target_file: dir.path().join("control.json"),
        object: "state.json".into(),
        shared_key_file: None,
    };
    let mut target = json!({"account":"devstoreaccount1","container":"control","prefix":"ops/",
        "endpoint":"http://127.0.0.1:10000/devstoreaccount1","auth":"emulator_shared_key"});
    let check = |value: &Value| {
        fs::write(&source.target_file, value.to_string()).unwrap();
        bootstrap_writer::connect(&source)
    };
    assert!(check(&target).is_err());
    target.as_object_mut().unwrap().remove("auth");
    target.as_object_mut().unwrap().remove("endpoint");
    assert!(check(&target).is_err());
    target["client_id"] = json!("00000000-0000-0000-0000-000000000000");
    assert!(check(&target).is_err());
    target["client_id"] = json!(linked(1).writer_identities[0].client_id);
    let (_, client) = check(&target).unwrap();
    assert!(bootstrap_writer::archive(&serde_json::from_value(target).unwrap(), &client).is_err());
}

#[test]
fn bootstrap_cannot_follow_a_legacy_installer_or_take_an_unfenced_step() {
    let dir = seed_tests::private_dir();
    let memory = Arc::new(Memory::default());
    let d = open(&memory, dir.path());
    let op = &Operations::operation_id(CLI_ACTOR, "contoso");
    reserved_with(&d, "contoso", |p| bound_installer(p, op));
    seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
    let manifest = seed::published(&d.ops, d.handoff().unwrap(), op).unwrap();
    let fence = seed_fence(&d.ops, op).unwrap();
    let action = Action {
        resource: "seed-bootstrap".into(),
        operation: "seed-bootstrap".into(),
        request_digest: sha256_hex(b"first writer"),
        destructive: false,
    };
    assert!(d.ops.record(op, &fence.attempt, &action).is_err());
    for wrong in [
        Action {
            resource: "another".into(),
            ..action.clone()
        },
        Action {
            destructive: true,
            ..action.clone()
        },
    ] {
        assert!(d.ops.record_fenced(op, &fence, &wrong).is_err());
    }
    let loaded = d.ops.load(op).unwrap();
    let profile = aca::Profile::resolve(&loaded).unwrap();
    let writer = profile
        .resources()
        .iter()
        .find(|r| r.app && r.ownership == aca::Ownership::Owned)
        .unwrap();
    assert_eq!(
        seed::install::authorize(&d.ops, &fence, op, &writer.resource, &manifest.receipt).unwrap(),
        Decision::Dispatch(2)
    );
    d.ops.settle_fenced(op, &fence, 2, "installed").unwrap();
    let journal = d.ops.journal(op).unwrap();
    assert!(d.ops.record_fenced(op, &fence, &action).is_err());
    assert_eq!(d.ops.journal(op).unwrap(), journal);
}

fn publication(input: &Value) -> bootstrap_writer::Publication {
    bootstrap_writer::Publication::new(serde_json::from_value(input.clone()).unwrap()).unwrap()
}

pub(super) fn with_publication(mut d: Deployments, op: &str, input: &Value) -> Deployments {
    d.writer_publications = Some(WriterPublications {
        controller: "66666666-7777-4888-8999-aaaaaaaaaaaa".into(),
        watch: false,
        approvals: BTreeMap::from([(op.to_owned(), publication(input))]),
        local_transfers: BTreeSet::new(),
        worker: control_state::PollThread::default(),
    });
    d
}

fn transfer_decision(intent: &Intent, acknowledgement: &Value) -> Value {
    json!({
        "schema":"vlite.local-writer-transfer/1",
        "operation_id":intent.operation_id,
        "tenant_id":intent.tenant_id,
        "principal":intent.principal,
        "request_digest":intent.request_digest,
        "accept_unknown_loss":true,
        "acknowledgement":acknowledgement,
    })
}

fn with_publication_watch(mut d: Deployments) -> Deployments {
    d.auto_seed_installer = true;
    d.writer_publications = Some(WriterPublications {
        controller: "66666666-7777-4888-8999-aaaaaaaaaaaa".into(),
        watch: true,
        approvals: BTreeMap::new(),
        local_transfers: BTreeSet::new(),
        worker: control_state::PollThread::default(),
    });
    d
}

fn publication_decision(intent: &Intent, request: &Value) -> Value {
    json!({
        "schema":"vlite.local-writer-publication/1",
        "operation_id":intent.operation_id, "tenant_id":intent.tenant_id,
        "principal":intent.principal, "request":request, "watch_transfer":true
    })
}

fn configuration_decision(intent: &Intent, grant: &str, transfer: &str, review: &Value) -> Value {
    json!({
        "schema":"vlite.local-writer-configuration/1",
        "operation_id":intent.operation_id, "tenant_id":intent.tenant_id,
        "principal":intent.principal, "request_digest":intent.request_digest,
        "publication_sha256":sha256_hex(grant.as_bytes()),
        "transfer_sha256":sha256_hex(transfer.as_bytes()),
        "controller_pending":true, "writer_review":review
    })
}

fn pending_decision(intent: &Intent, configuration: &str, approval: &(Vec<u8>, String)) -> Value {
    json!({
        "schema":"vlite.local-writer-pending/1",
        "operation_id":intent.operation_id, "tenant_id":intent.tenant_id,
        "principal":intent.principal, "request_digest":intent.request_digest,
        "configuration_sha256":sha256_hex(configuration.as_bytes()),
        "approval_sha256":sha256_hex(&approval.0), "approval_version":approval.1,
        "initialize_once":true, "renew_pending":true
    })
}

fn with_pending_watch(d: Deployments) -> Deployments {
    let mut d = with_publication_watch(d);
    d.pending_refusals = Some(Mutex::default());
    d.pending_refresh = Some(control_state::PollThread::default());
    d
}

fn pending_controller(rest: &Fixture, dir: &Path) -> (Arc<Deployments>, Arc<Memory>, Arc<Memory>) {
    let d = Arc::new(with_pending_watch(open(&rest.memory, dir)));
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    let projection = Arc::new(Memory::default());
    let archive = data.clone();
    let control = projection.clone();
    assert!(
        d.loopback
            .set(bootstrap_writer::Loopback {
                connect: Box::new(move |t| {
                    if t.container == "sets" {
                        Ok(Sets::new(
                            meta.clone(),
                            archive.clone(),
                            false,
                            t.prefix.clone(),
                        ))
                    } else {
                        Ok(Sets::new(
                            control.clone(),
                            control.clone(),
                            false,
                            t.prefix.clone(),
                        ))
                    }
                }),
                probe: Box::new(|| panic!("pending cannot contact ARM")),
                usages: Box::new(|| panic!("unexpected quota check")),
            })
            .is_ok()
    );
    (d, data, projection)
}

fn install_decision(dir: &Path, op: &str, kind: &str, value: &Value) {
    let path = dir.join(format!("tenant-{kind}-{op}.json"));
    fs::write(&path, value.to_string()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn prepare_pending(
    rest: &mut Fixture,
    d: &Arc<Deployments>,
    log: &audit::Log,
    watch: &mut bootstrap_writer::PublicationWatch,
    name: &str,
) -> (Intent, Value) {
    let (intent, request) = issue_running(rest, d.clone(), name);
    let op = &intent.operation_id;
    let dir = &d.locked_admin.as_ref().unwrap().0;
    let write = |kind, value| install_decision(dir, op, kind, value);
    let review =
        |which| bootstrap_writer::publication_review(d, &intent, &intent.principal, which).unwrap();
    let mut grant = publication_decision(&intent, &request);
    grant["watch_configuration"] = json!(true);
    write("publication", &grant);
    watch.poll(d, Some(log)).unwrap();
    let transfer = transfer_decision(&intent, &review(StatusReview::Seed)["acknowledgement"]);
    write("transfer", &transfer);
    watch.poll(d, Some(log)).unwrap();
    let mut config = configuration_decision(
        &intent,
        &grant.to_string(),
        &transfer.to_string(),
        &review(StatusReview::Writer),
    );
    if !d.dedicated_aca_profiles.is_empty() {
        config["watch_capacity"] = json!(true);
    }
    write("configuration", &config);
    watch.poll(d, Some(log)).unwrap();
    let approval = d
        .ops
        .get(&d.ops.name(op, "successor-approval.json"))
        .unwrap()
        .unwrap();
    let pending = pending_decision(&intent, &config.to_string(), &approval);
    (intent, pending)
}

fn refresh_watched(
    d: &Deployments,
    audit: Option<&audit::Log>,
    cursor: &mut String,
) -> Result<(), ApiError> {
    d.refresh_next_with(
        cursor,
        |_, _| panic!("no installer"),
        |d, op, r| {
            bootstrap_writer::refresh(d, audit, op, r, |t| {
                bootstrap_writer::controller_archive(d, t, r.controller(d)?)
            })
        },
    )
}

#[test]
fn waiting_creates_do_not_consume_the_watched_writers_renewal_batch() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, _, projection) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let (intent, decision) = prepare_pending(&mut rest, &d, &log, &mut watch, "approved");
    let op = &intent.operation_id;
    install_decision(dir.path(), op, "pending", &decision);
    let mut cursor = String::new();
    refresh_watched(&d, Some(&log), &mut cursor).unwrap();
    assert_eq!(&cursor, op);
    let object = projection
        .names()
        .into_iter()
        .find(|n| n.ends_with("projection.json"))
        .unwrap();
    let revision = || {
        serde_json::from_slice::<projection::Projection>(&projection.raw(&object).unwrap())
            .unwrap()
            .witness_revision()
    };
    assert_eq!(revision(), 1);

    // Start just after the last renewal. Every other Create has a validator
    // but no local Pending decision, regardless of operation ID ordering.
    for i in 0..PENDING_BATCH {
        issue_running(&mut rest, d.clone(), &format!("waiting-{i}"));
    }
    assert_eq!(
        d.objects.read().unwrap().0.pending_candidates().count(),
        PENDING_BATCH + 1
    );
    refresh_watched(&d, Some(&log), &mut cursor).unwrap();
    assert_eq!(revision(), 2);
    assert_eq!(&cursor, op);
}

#[test]
fn a_slow_archive_does_not_stop_another_pending_writers_renewals() {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, _, projection) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let mut ops = ["slow-one", "slow-two"].map(|name| {
        let (intent, decision) = prepare_pending(&mut rest, &d, &log, &mut watch, name);
        install_decision(dir.path(), &intent.operation_id, "pending", &decision);
        intent.operation_id
    });
    ops.sort();
    let [slow, fast] = ops;
    let admin = dir.path().to_owned();
    let (entered, waiting) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let blocked = Mutex::new(Some(blocked));
    let (send, completed) = mpsc::channel();
    let held = slow.clone();
    d.start_pending_over(
        |_, _| panic!("no legacy installer"),
        move |d, op, renewal| {
            if op == held {
                entered.send(()).unwrap();
            }
            bootstrap_writer::refresh(d, Some(&log), op, renewal, |target| {
                if op == held {
                    let gate = blocked.lock().unwrap().take();
                    if let Some(gate) = gate {
                        gate.recv_timeout(Duration::from_secs(20)).unwrap();
                    }
                }
                bootstrap_writer::controller_archive(d, target, renewal.controller(d)?)
            })?;
            send.send(op.to_owned()).unwrap();
            Ok(())
        },
        move || model_overlay(&admin),
    )
    .unwrap();
    let timeout = Duration::from_secs(7);
    waiting.recv_timeout(timeout).unwrap();
    let first = completed.recv_timeout(timeout);
    let second = first.as_ref().ok().map(|_| completed.recv_timeout(timeout));
    let overlapped = waiting.try_recv().is_ok();
    let witnessed = projection
        .names()
        .iter()
        .filter(|name| name.ends_with("projection.json"))
        .count();
    // Withdraw the blocked operation before its last authorization check.
    fs::remove_file(dir.path().join(format!("tenant-pending-{slow}.json"))).unwrap();
    release.send(()).unwrap();
    d.stop_pending();
    assert_eq!(first.unwrap(), fast);
    assert_eq!(second.unwrap().unwrap(), fast);
    assert!(!overlapped);
    assert_eq!(witnessed, 1);
    assert!(
        d.ops
            .get(&d.ops.name(&slow, "successor-pending-initialization.json"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn pending_workers_share_a_bound_across_ticks_and_drain_on_stop() {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, _, _) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let mut ops = BTreeSet::new();
    for i in 0..=PENDING_BATCH {
        let name = format!("pending-{i}");
        let (intent, decision) = prepare_pending(&mut rest, &d, &log, &mut watch, &name);
        install_decision(dir.path(), &intent.operation_id, "pending", &decision);
        ops.insert(intent.operation_id);
    }
    let last = ops.pop_last().unwrap();
    let admin = dir.path().to_owned();
    let (send, entered) = mpsc::channel();
    d.start_pending_over(
        |_, _| panic!("no legacy installer"),
        move |_, op, _| {
            let (release, blocked) = mpsc::channel();
            send.send((op.to_owned(), release)).unwrap();
            blocked.recv_timeout(Duration::from_secs(20)).unwrap();
            Ok(())
        },
        move || model_overlay(&admin),
    )
    .unwrap();
    let mut held = Vec::new();
    for _ in 0..PENDING_BATCH {
        let (op, release) = entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(ops.remove(&op));
        held.push(release);
    }
    assert!(matches!(
        entered.recv_timeout(PENDING_INTERVAL * 2),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    held.pop().unwrap().send(()).unwrap();
    let (op, release) = entered.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(op, last, "the cursor must resume at the waiting tenant");
    held.push(release);
    let (done, stopped) = mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            d.stop_pending();
            done.send(()).unwrap();
        });
        assert_eq!(
            stopped.recv_timeout(Duration::from_millis(150)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        for release in held {
            release.send(()).unwrap();
        }
        stopped.recv_timeout(Duration::from_secs(5)).unwrap();
    });
}

#[test]
fn busy_writer_does_not_stall_another_tenants_pending_admission() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, _, projection) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let mut ops = ["tenant-one", "tenant-two"].map(|name| {
        let (intent, decision) = prepare_pending(&mut rest, &d, &log, &mut watch, name);
        install_decision(dir.path(), &intent.operation_id, "pending", &decision);
        intent.operation_id
    });
    ops.sort();
    let [busy, other] = ops;
    let marker = |op| {
        d.ops
            .get(&d.ops.name(op, "successor-pending-initialization.json"))
            .unwrap()
    };
    let revisions = || {
        let mut values: Vec<_> = projection
            .names()
            .iter()
            .filter(|n| n.ends_with("projection.json"))
            .map(|n| {
                serde_json::from_slice::<projection::Projection>(&projection.raw(n).unwrap())
                    .unwrap()
                    .witness_revision()
            })
            .collect();
        values.sort();
        values
    };
    let tick = || refresh_watched(&d, Some(&log), &mut String::new());
    let busy_tick = || {
        let lock = d.seed_lock(&busy).unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let guard = lock.lock().unwrap();
            scope.spawn(|| {
                model_overlay(dir.path());
                send.send(tick().map_err(|e| (e.status, e.code))).unwrap();
            });
            let result = recv.recv_timeout(std::time::Duration::from_secs(5));
            drop(guard);
            assert_eq!(
                result.unwrap(),
                Err((StatusCode::SERVICE_UNAVAILABLE, "pending_writer_busy"))
            );
        });
    };
    busy_tick();
    assert!(marker(&busy).is_none());
    let other_marker = marker(&other).unwrap();
    assert_eq!(revisions(), [1]);
    tick().unwrap();
    let busy_marker = marker(&busy).unwrap();
    assert_eq!(revisions(), [1, 2]);
    busy_tick();
    assert_eq!(revisions(), [1, 3]);
    tick().unwrap();
    assert_eq!(revisions(), [2, 4]);
    assert_eq!(marker(&busy).unwrap(), busy_marker);
    assert_eq!(marker(&other).unwrap(), other_marker);
}

#[test]
fn watched_pending_requires_current_decisions_and_never_recreates_admission() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, data, projection) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let (intent, pending) = prepare_pending(&mut rest, &d, &log, &mut watch, "validator-watch");
    let op = &intent.operation_id;
    let path = |kind| dir.path().join(format!("tenant-{kind}-{op}.json"));
    let write = |kind, value: &Value| install_decision(dir.path(), op, kind, value);
    let spent = d.ops.name(op, "successor-pending-initialization.json");
    let journal = d.ops.read_journal(op).unwrap();
    let refresh = |audit| refresh_watched(&d, audit, &mut String::new());
    let tick = || refresh(Some(&log));
    tick().unwrap();
    assert!(
        rest.memory.raw(&spent).is_none(),
        "configuration is not permission"
    );
    let rearm = || {
        fs::remove_file(path("pending")).unwrap();
        tick().unwrap();
        write("pending", &pending);
    };
    for (key, bad) in [
        ("principal", json!("other")),
        ("configuration_sha256", json!("f".repeat(64))),
        ("approval_sha256", json!("0".repeat(64))),
        ("approval_version", json!("changed")),
        ("initialize_once", json!(false)),
        ("renew_pending", json!("true")),
        ("deploy", json!(true)),
    ] {
        let mut wrong = pending.clone();
        wrong[key] = bad;
        write("pending", &wrong);
        assert!(tick().is_err(), "{key}");
        write("pending", &pending);
        tick().unwrap();
        assert!(rest.memory.raw(&spent).is_none(), "no rearm on edit: {key}");
        rearm();
    }
    assert!(refresh(None).is_err());
    for (kind, code) in [
        ("pending", "local_writer_pending_invalid"),
        ("configuration", "local_writer_configuration_invalid"),
        ("transfer", "local_writer_transfer_invalid"),
        ("publication", "local_writer_publication_invalid"),
    ] {
        let file = path(kind);
        data.hook(Op::Get, "", move || {
            let saved = file.with_extension("previous");
            fs::rename(&file, &saved).unwrap();
            fs::copy(saved, file).unwrap();
        });
        assert_eq!(tick().unwrap_err().code, code);
        rearm();
    }
    assert!(rest.memory.raw(&spent).is_none());
    assert!(projection.names().is_empty());
    tick().unwrap();
    let marker = d.ops.get(&spent).unwrap().unwrap();
    let object = projection
        .names()
        .into_iter()
        .find(|n| n.ends_with("projection.json"))
        .unwrap();
    let revision = || {
        serde_json::from_slice::<projection::Projection>(&projection.raw(&object).unwrap())
            .unwrap()
            .witness_revision()
    };
    assert_eq!(revision(), 1);
    tick().unwrap();
    assert_eq!(revision(), 2);
    fs::remove_file(path("pending")).unwrap();
    tick().unwrap();
    assert_eq!(revision(), 2);
    write("pending", &pending);
    tick().unwrap();
    assert_eq!(revision(), 3);
    // A control-store change during validation invalidates this write, not
    // the operator's grant. The next tick must read both stores again.
    let store = rest.memory.clone();
    projection.hook(Op::Get, &object, move || {
        let current = store.clone();
        store.hook(Op::Get, "successor-approval.json", move || {
            current.set_raw(CONTROL, &current.raw(CONTROL).unwrap());
        });
    });
    assert_eq!(tick().unwrap_err().code, "projection_source_changed");
    assert_eq!(revision(), 3);
    tick().unwrap();
    assert_eq!(revision(), 4);
    let same = projection.raw(&object).unwrap();
    let competing = projection.clone();
    let key = object.clone();
    projection.hook(Op::Put, &object, move || competing.set_raw(&key, &same));
    assert_eq!(tick().unwrap_err().code, "projection_conflict");
    assert_eq!(revision(), 4);
    tick().unwrap();
    assert_eq!(revision(), 5);

    // The last source read itself can block while consent disappears.
    let file = path("pending");
    let store = rest.memory.clone();
    projection.hook(Op::Get, &object, move || {
        let source = store.clone();
        store.hook(Op::Get, "successor-approval.json", move || {
            source.hook(Op::Get, CONTROL, move || fs::remove_file(file).unwrap());
        });
    });
    assert_eq!(tick().unwrap_err().code, "local_writer_pending_invalid");
    assert_eq!(revision(), 5);
    tick().unwrap();
    write("pending", &pending);
    projection.remove(&object);
    assert_eq!(tick().unwrap_err().code, "projection_pending_changed");
    rearm();
    assert_eq!(tick().unwrap_err().code, "projection_pending_changed");
    assert!(projection.raw(&object).is_none());
    assert_eq!(d.ops.get(&spent).unwrap().unwrap(), marker);
    assert_eq!(d.ops.read_journal(op).unwrap(), journal);
    assert!(reserved_create(&d.objects.read().unwrap().0, &intent));
}

fn live_capacity_request(
    op: &str,
    configuration: &str,
    acknowledgement: &Value,
    approval: &(Vec<u8>, String),
    scratch: &Path,
) -> Value {
    let candidate = capacity_trial(
        &json!({"step":{
            "acknowledgement":acknowledgement,
            "work_dir":scratch, "scratch_bytes":128u64 << 20
        }}),
        &json!({
            "exercise":{"platform":{"binary_sha256":crate::server::writer_authority::image::capacity::fresh_binary_sha256().unwrap()}},
            "requirements":{
                "approval_sha256":sha256_hex(&approval.0),
                "restore":{"restored_bytes":96, "segment_bytes":0},
                "first_write":{"growth_bytes":1u64 << 20}
            }
        }),
    );
    json!({
        "schema":"vlite.local-writer-capacity/1", "operation_id":op,
        "configuration_sha256":sha256_hex(configuration.as_bytes()),
        "approval_version":approval.1, "step":candidate["step"]
    })
}

#[test]
#[cfg(target_arch = "x86_64")]
fn live_capacity_requires_separate_consent_before_deployment_review() {
    use crate::server::writer_authority::image::capacity::PENDING_PROFILE;
    use bootstrap_writer::PublicationWatch;
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (d, data, _) = pending_controller(&rest, dir.path());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = PublicationWatch::default();
    let (intent, _) = prepare_pending(&mut rest, &d, &log, &mut watch, "live-capacity");
    let op = &intent.operation_id;
    let path = |kind: &str| dir.path().join(format!("tenant-{kind}-{op}.json"));
    let read =
        |kind: &str| -> Value { serde_json::from_slice(&fs::read(path(kind)).unwrap()).unwrap() };
    let write = |kind: &str, value: &Value| install_decision(dir.path(), op, kind, value);
    let approval = d
        .ops
        .get(&d.ops.name(op, "successor-approval.json"))
        .unwrap()
        .unwrap();
    let deployment = d.ops.name(op, "successor-deployment-approval.json");
    let control = d.objects.read().unwrap().1;
    let journal = d.ops.read_journal(op).unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let mut config = read("configuration");
    config["watch_capacity"] = json!(true);
    let mut request = live_capacity_request(
        op,
        &config.to_string(),
        &read("transfer")["acknowledgement"],
        &approval,
        scratch.path(),
    );
    let restart = || {
        let mut watch = PublicationWatch::default();
        for _ in 0..3 {
            watch.poll(&d, Some(&log)).unwrap();
        }
        watch
    };
    write("capacity", &request);
    watch.poll(&d, Some(&log)).unwrap();
    assert!(!path("measured").exists(), "no opt-in");
    write("configuration", &config);
    let mut watch = restart();
    let rearm = |watch: &mut PublicationWatch, kind: &str| {
        fs::remove_file(path(kind)).unwrap();
        watch.poll(&d, Some(&log)).unwrap();
    };
    for (field, value) in [
        ("configuration_sha256", json!("0".repeat(64))),
        ("approval_version", json!("stale")),
        ("step", json!({"kind":"publish"})),
    ] {
        let mut wrong = request.clone();
        wrong[field] = value;
        write("capacity", &wrong);
        assert!(watch.poll(&d, Some(&log)).is_err());
        write("capacity", &request);
        watch.poll(&d, Some(&log)).unwrap();
        assert!(!path("measured").exists());
        rearm(&mut watch, "capacity");
    }
    write("capacity", &request);
    assert!(watch.poll(&d, None).is_err());
    rearm(&mut watch, "capacity");
    let mut invalid = request.clone();
    invalid["step"]["binary_sha256"] = json!("0".repeat(64));
    write("capacity", &invalid);
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "seed_successor_measurement_failed"
    );
    assert!(!path("trial").exists(), "rejected before taking a pin");
    rearm(&mut watch, "capacity");
    let mut nested = request.clone();
    let inside = tempfile::tempdir_in(dir.path()).unwrap();
    nested["step"]["work_dir"] = json!(inside.path());
    write("capacity", &nested);
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_capacity_invalid"
    );
    assert!(!path("trial").exists());
    rearm(&mut watch, "capacity");
    write("capacity", &request);
    let name = d.ops.name(op, "successor-approval.json");
    let (store, key, bytes) = (rest.memory.clone(), name.clone(), approval.0.clone());
    data.hook(Op::Get, "", move || store.set_raw(&key, &bytes));
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert!(!path("trial").exists());
    rearm(&mut watch, "capacity");
    request["approval_version"] = json!(d.ops.get(&name).unwrap().unwrap().1);
    assert_ne!(request["approval_version"], approval.1);
    write("capacity", &request);
    watch.poll(&d, Some(&log)).unwrap();
    let report = read("measured");
    let measured = &report["bootstrap"];
    assert_eq!(measured["stage"], "capacity_measured");
    assert_eq!(measured["qualified"], false);
    assert_eq!(measured["deployable"], false);
    assert_eq!(measured["runtime_files"].as_array().unwrap().len(), 6);
    regenerate_capacity(&request, measured);
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert!(d.ops.get(&deployment).unwrap().is_none());
    let saved = fs::read(path("measured")).unwrap();
    assert_eq!(read("trial"), sha256_hex(&saved));
    fs::rename(path("measured"), path("retained")).unwrap();
    assert_eq!(
        restart().poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_measurement_unverified"
    );
    assert!(
        !path("measured").exists(),
        "no second trial after interruption"
    );
    write("measured", &json!({}));
    assert_eq!(
        restart().poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_measurement_unverified"
    );
    assert_eq!(read("measured"), json!({}));
    fs::rename(path("retained"), path("measured")).unwrap();
    let mut watch = restart();
    watch.poll(&d, Some(&log)).unwrap();
    assert_eq!(fs::read(path("measured")).unwrap(), saved);
    let accept = json!({
        "schema":"vlite.local-writer-deployment/1", "operation_id":op,
        "capacity_sha256":sha256_hex(request.to_string().as_bytes()),
        "measured_sha256":sha256_hex(&saved), "approval":measured["deployment_draft"]
    });
    let mut wrong = accept.clone();
    wrong["approval"]["projection_sha256"] = json!("0".repeat(64));
    write("deployment", &wrong);
    assert!(watch.poll(&d, Some(&log)).is_err());
    rearm(&mut watch, "deployment");
    write("deployment", &accept);
    let result = path("measured");
    data.hook(Op::Get, "", move || {
        let saved = result.with_extension("saved");
        fs::rename(&result, &saved).unwrap();
        fs::copy(saved, result).unwrap();
    });
    assert!(watch.poll(&d, Some(&log)).is_err());
    assert!(d.ops.get(&deployment).unwrap().is_none());
    rearm(&mut watch, "deployment");
    let mut launch = accept.clone();
    launch["schema"] = json!("vlite.local-writer-deployment/2");
    launch["launch"] = json!(PENDING_PROFILE);
    write("deployment", &launch);
    watch.poll(&d, Some(&log)).unwrap();
    let saved = d.ops.get(&deployment).unwrap().unwrap();
    let approved: Value = serde_json::from_slice(&saved.0).unwrap();
    assert_eq!(approved["approval"], accept["approval"]);
    watch.poll(&d, None).unwrap();
    write("deployment", &accept);
    watch.poll(&d, Some(&log)).unwrap();
    // Review-only must stay idle, but the same running watcher must still
    // notice an explicit switch to Pending launch.
    watch.poll(&d, None).unwrap();
    launch["launch"] = json!("active");
    write("deployment", &launch);
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_deployment_invalid"
    );
    rearm(&mut watch, "deployment");
    launch["launch"] = json!(PENDING_PROFILE);
    write("deployment", &launch);
    watch.poll(&d, None).unwrap(); // Still waiting for separate initialization.
    write("deployment", &accept);
    let mut watch = restart();
    watch.poll(&d, Some(&log)).unwrap();
    watch.poll(&d, Some(&log)).unwrap();
    assert_eq!(d.ops.get(&deployment).unwrap().unwrap(), saved);
    assert_eq!(d.objects.read().unwrap().1, control);
    assert_eq!(d.ops.read_journal(op).unwrap(), journal);
    assert!(seed::custody::first_writer::initialization_unused(&d.ops, op).unwrap());
    assert!(
        d.ops
            .get(&d.ops.name(op, "successor-delivery.json"))
            .unwrap()
            .is_none()
    );
    assert!(matches!(hold_admin_dir(dir.path(), ""), Err(e) if e.code == "admin_dir_busy"));
}

#[test]
fn watched_configuration_requires_current_private_review_and_preserves_the_first_decision() {
    use bootstrap_writer::PublicationWatch;
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let d = Arc::new(with_publication_watch(open(&rest.memory, dir.path())));
    let log = audit::Log::open(dir.path()).unwrap();
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    let archive = data.clone();
    type Read = Box<dyn FnOnce() -> Result<Value, String> + Send>;
    struct Usage(Arc<std::sync::Mutex<std::sync::mpsc::Receiver<Read>>>);
    impl aca::preflight_evidence::Usages for Usage {
        fn environment_usages(&self, environment: &str) -> Result<Value, String> {
            assert_eq!(environment, STORAGE.split_once("/storages/").unwrap().0);
            let read = self
                .0
                .lock()
                .unwrap()
                .try_recv()
                .expect("unexpected quota GET");
            read()
        }
    }
    let (send, reads) = std::sync::mpsc::channel::<Read>();
    let reads = Arc::new(std::sync::Mutex::new(reads));
    assert!(
        d.loopback
            .set(bootstrap_writer::Loopback {
                connect: Box::new(move |t| Ok(Sets::new(
                    meta.clone(),
                    archive.clone(),
                    false,
                    t.prefix.clone()
                ))),
                probe: Box::new(|| panic!("configuration cannot contact ARM")),
                usages: Box::new(move || Box::new(Usage(reads.clone()))),
            })
            .is_ok()
    );
    let (intent, request) = issue_running(&mut rest, d.clone(), "reviewed");
    let op = &intent.operation_id;
    let approval = d.ops.name(op, "successor-approval.json");
    let path = |kind| dir.path().join(format!("tenant-{kind}-{op}.json"));
    let write = |kind, value: &Value| {
        fs::write(path(kind), value.to_string()).unwrap();
        fs::set_permissions(path(kind), fs::Permissions::from_mode(0o600)).unwrap();
    };
    let preview =
        |kind| bootstrap_writer::publication_review(&d, &intent, &intent.principal, kind).unwrap();
    let mut watch = PublicationWatch::default();
    let mut grant = publication_decision(&intent, &request);
    grant["watch_configuration"] = json!(true);
    grant["watch_transfer"] = json!(false);
    write("publication", &grant);
    assert_eq!(
        PublicationWatch::default()
            .poll(&d, Some(&log))
            .unwrap_err()
            .code,
        "local_writer_publication_invalid"
    );
    grant["watch_transfer"] = json!(true);
    write("publication", &grant);
    watch.poll(&d, Some(&log)).unwrap();
    let transfer = transfer_decision(&intent, &preview(StatusReview::Seed)["acknowledgement"]);
    write("transfer", &transfer);
    watch.poll(&d, Some(&log)).unwrap();
    let review = preview(StatusReview::Writer);
    let decision =
        configuration_decision(&intent, &grant.to_string(), &transfer.to_string(), &review);
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(d.clone()));
    let admin = dir.path().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let route = format!("/v1/admin/tenant-deployment-operations/{op}?capacity_review=true");
    let sizing = || rt.block_on(rest.call("GET", &route, None));
    let compute_path = format!("/v1/admin/tenant-deployment-operations/{op}?compute_review=true");
    let compute = || rt.block_on(rest.call("GET", &compute_path, None));
    assert_eq!(compute().1["error"]["code"], "compute_review_unbound");
    assert_eq!(sizing().1["error"]["code"], "capacity_review_unbound");
    let journal = d.ops.read_journal(op).unwrap();
    let control = d.objects.read().unwrap().1;
    watch.poll(&d, Some(&log)).unwrap();
    assert!(d.ops.get(&approval).unwrap().is_none());
    let rearm = |watch: &mut PublicationWatch| {
        write("configuration", &decision);
        watch.poll(&d, Some(&log)).unwrap();
        assert!(
            d.ops.get(&approval).unwrap().is_none(),
            "editing does not rearm"
        );
        fs::remove_file(path("configuration")).unwrap();
        watch.poll(&d, Some(&log)).unwrap();
    };
    for (field, value) in [
        ("principal", json!("other")),
        ("publication_sha256", json!("f".repeat(64))),
        ("transfer_sha256", json!("0".repeat(64))),
        ("controller_pending", json!("true")),
        ("deployable", json!(true)),
    ] {
        let mut wrong = decision.clone();
        wrong[field] = value;
        write("configuration", &wrong);
        assert_eq!(
            watch.poll(&d, Some(&log)).unwrap_err().code,
            "local_writer_configuration_invalid"
        );
        rearm(&mut watch);
    }
    let mut wrong = decision.clone();
    wrong["writer_review"]["projection_sha256"]["trust.json"] = json!("a".repeat(64));
    write("configuration", &wrong);
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "successor_approval_mismatch"
    );
    rearm(&mut watch);
    write("configuration", &decision);
    assert!(watch.poll(&d, None).is_err(), "synchronous audit required");
    rearm(&mut watch);
    for (kind, code) in [
        ("configuration", "local_writer_configuration_invalid"),
        ("transfer", "local_writer_transfer_invalid"),
        ("publication", "local_writer_publication_invalid"),
    ] {
        write("configuration", &decision);
        let file = path(kind);
        data.hook(Op::Get, "", move || {
            let saved = file.with_extension("previous");
            fs::rename(&file, &saved).unwrap();
            fs::copy(saved, file).unwrap();
        });
        assert_eq!(watch.poll(&d, Some(&log)).unwrap_err().code, code);
        rearm(&mut watch);
    }
    write("configuration", &decision);
    assert_eq!(sizing().1["error"]["code"], "successor_approval_missing");
    assert_eq!(compute().1["error"]["code"], "successor_approval_missing");
    watch.poll(&d, Some(&log)).unwrap();
    let recorded = d.ops.get(&approval).unwrap().unwrap();
    let stored: Value = serde_json::from_slice(&recorded.0).unwrap();
    assert_eq!(stored["approval"], review["approval_draft"]);
    assert_eq!(stored["schema"], "vlite.seed-successor-approval/2");
    assert_eq!(stored["controller_pending"], true);
    let (status, response) = sizing();
    assert_eq!(status, StatusCode::OK, "{}", response["error"]);
    let sized = &response["capacity_review"];
    assert_eq!(
        bootstrap_writer::publication_review(&d, &intent, "another-admin", StatusReview::Capacity)
            .unwrap_err()
            .code,
        "capacity_review_unbound"
    );
    assert_eq!(sized["approval_sha256"], sha256_hex(&recorded.0));
    assert_eq!(sized["authority_revision"], review["authority_revision"]);
    assert_eq!(sized["qualified"], false);
    assert_eq!(sized["deployable"], false);
    assert_eq!(sizing().1, response);
    assert_eq!(compute().1["error"]["code"], "qualification_missing");
    assert_eq!(
        bootstrap_writer::publication_review(&d, &intent, "another-admin", StatusReview::Compute)
            .unwrap_err()
            .code,
        "compute_review_unbound"
    );
    let mut plan = request.clone();
    plan["step"] = json!({"kind":"writer_plan","acknowledgement":transfer["acknowledgement"]});
    let plan = bootstrap_writer::execute(&d, None, op, plan.to_string().as_bytes(), |target| {
        (d.loopback.get().unwrap().connect)(target)
    })
    .unwrap();
    let record = compute_record(&plan["bootstrap"]["plan"]);
    let preflight = dir.path().join(aca::preflight_evidence::RECORD);
    fs::create_dir_all(preflight.parent().unwrap()).unwrap();
    let mut expired = record.clone();
    expired["qualification"]["expires_unix_ms"] = json!(now() - 1);
    fs::write(&preflight, expired.to_string()).unwrap();
    assert_eq!(compute().1["error"]["code"], "qualification_missing");
    let mut limited = record.clone();
    limited["budget"]["max_cores_milli"] = json!(999);
    fs::write(&preflight, limited.to_string()).unwrap();
    send.send(Box::new(|| Ok(cores_usage(4.0)))).unwrap();
    assert_eq!(compute().1["error"]["code"], "budget_unapproved");
    fs::write(&preflight, record.to_string()).unwrap();
    send.send(Box::new(|| Err("http_403".into()))).unwrap();
    let (status, denied) = compute();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(denied["error"]["code"], "quota_unproven");
    assert!(
        denied["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Microsoft.App/managedEnvironments/usages/read")
    );
    send.send(Box::new(|| {
        let meter = cores_usage(0.0)["value"][0].clone();
        Ok(json!({"value":[meter, meter]}))
    }))
    .unwrap();
    assert_eq!(compute().1["error"]["code"], "quota_unproven");
    send.send(Box::new(|| Ok(cores_usage(4.0)))).unwrap();
    let (code, checked) = compute();
    assert_eq!(code, StatusCode::OK, "{}", checked["error"]);
    assert_eq!(
        checked,
        json!({
            "operation":response["operation"],
            "compute_review":{
                "epoch":2, "authority_revision":review["authority_revision"],
                "approval_sha256":sized["approval_sha256"],"qualified":false,"deployable":false,
                "peak":{"apps":1,"cores_milli":1000,"memory_mib":2048},
            }
        })
    );
    send.send(Box::new(|| Ok(cores_usage(4.25)))).unwrap();
    assert_eq!(compute().1["error"]["code"], "quota_exceeded");
    let file = preflight.clone();
    send.send(Box::new(move || {
        fs::remove_file(file).unwrap();
        Ok(cores_usage(0.0))
    }))
    .unwrap();
    assert_eq!(compute().1["error"]["code"], "qualification_missing");
    fs::write(&preflight, record.to_string()).unwrap();
    let intent_name = d.ops.name(op, "successor-delivery.json");
    assert!(rest.memory.raw(&intent_name).is_none());
    assert!(
        d.ops
            .get(&d.ops.name(op, "successor-deployment-approval.json"))
            .unwrap()
            .is_none()
    );
    let memory = rest.memory.clone();
    let name = intent_name.clone();
    send.send(Box::new(move || {
        memory.set_raw(&name, b"{}");
        Ok(cores_usage(0.0))
    }))
    .unwrap();
    assert_eq!(
        compute().1["error"]["code"],
        "successor_deployment_mismatch"
    );
    assert_eq!(
        compute().1["error"]["code"],
        "successor_deployment_mismatch"
    );
    rest.memory.remove(&intent_name);
    let file = path("configuration");
    send.send(Box::new(move || {
        fs::remove_file(file).unwrap();
        Ok(cores_usage(0.0))
    }))
    .unwrap();
    assert_eq!(compute().0, StatusCode::CONFLICT);
    assert_eq!(compute().1["error"]["code"], "compute_review_unbound");
    write("configuration", &decision);
    assert_eq!(d.ops.get(&approval).unwrap().unwrap(), recorded);
    for (field, value) in [
        ("transfer_sha256", json!("f".repeat(64))),
        ("writer_review", json!({})),
        ("controller_pending", json!(false)),
    ] {
        let mut wrong = decision.clone();
        wrong[field] = value;
        write("configuration", &wrong);
        assert_eq!(sizing().0, StatusCode::CONFLICT, "{field}");
    }
    write("configuration", &decision);
    let file = path("configuration");
    data.hook(Op::Get, "", move || {
        let saved = file.with_extension("replaced");
        fs::rename(&file, &saved).unwrap();
        fs::copy(saved, file).unwrap();
    });
    assert_eq!(sizing().0, StatusCode::CONFLICT);
    let restart = || {
        let mut watch = PublicationWatch::default();
        watch.poll(&d, Some(&log)).unwrap();
        watch.poll(&d, Some(&log)).unwrap();
        watch.poll(&d, Some(&log))
    };
    restart().unwrap();
    let mut manual = decision.clone();
    manual["controller_pending"] = json!(false);
    write("configuration", &manual);
    assert_eq!(restart().unwrap_err().code, "successor_approval_conflict");
    assert_eq!(d.ops.get(&approval).unwrap().unwrap(), recorded);
    assert_eq!(d.ops.read_journal(op).unwrap(), journal);
    assert_eq!(d.objects.read().unwrap().1, control);
    assert!(seed::custody::first_writer::initialization_unused(&d.ops, op).unwrap());
    assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
    write("configuration", &decision);
    let memory = rest.memory.clone();
    let name = approval.clone();
    data.hook(Op::Get, "", move || {
        memory.set_raw(&name, &memory.raw(&name).unwrap());
    });
    let (status, stale) = sizing();
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(stale.get("capacity_review").is_none());
    let memory = rest.memory.clone();
    send.send(Box::new(move || {
        memory.set_raw(&approval, &memory.raw(&approval).unwrap());
        Ok(cores_usage(0.0))
    }))
    .unwrap();
    assert_eq!(compute().1["error"]["code"], "successor_approval_mismatch");
}

#[test]
fn live_publication_watch_needs_private_custody_but_no_preexisting_tenant() {
    let dir = seed_tests::private_dir();
    let (config, mut doc) = runtime_files(dir.path());
    doc["watch_writer_publications"] = json!(true);
    fs::write(&config, doc.to_string()).unwrap();
    let open = || TenantDeploymentsConfig::read(&config)?.open(dir.path());
    assert!(open().is_err(), "no emulator or ambient controller");
    doc["shared_key_file"] = Value::Null;
    fs::write(
        dir.path().join("target.json"),
        json!({
            "account":"acct","container":"control","prefix":"ops/",
            "client_id":"66666666-7777-4888-8999-aaaaaaaaaaaa"
        })
        .to_string(),
    )
    .unwrap();
    fs::write(&config, doc.to_string()).unwrap();
    model_overlay(dir.path());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750)).unwrap();
    assert!(open().err().unwrap().contains("seed_key_custody_unproven"));
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let watched = open().unwrap();
    let grants = watched.0.writer_publications.as_ref().unwrap();
    assert!(grants.watch && grants.approvals.is_empty());
    assert!(watched.0.writer_renewals.is_none() && watched.0.pending_refresh.is_none());
    drop(watched);
    doc["watch_writer_pending"] = json!(true);
    doc["watch_writer_publications"] = json!(false);
    fs::write(&config, doc.to_string()).unwrap();
    assert!(
        open().is_err(),
        "pending cannot replace the publication watch"
    );
    doc["watch_writer_publications"] = json!(true);
    doc["ready"] = json!("successor");
    fs::write(&config, doc.to_string()).unwrap();
    let watched = open().unwrap();
    assert!(watched.0.pending_refresh.is_some() && !watched.0.legacy_refresh);
    assert!(watched.0.writer_renewals.is_none());
}

#[test]
fn watched_creates_rotate_past_refusal_and_default_to_publication_only() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let d = Arc::new(with_publication_watch(open(&rest.memory, dir.path())));
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    assert!(
        d.loopback
            .set(bootstrap_writer::Loopback {
                connect: Box::new(move |t| Ok(Sets::new(
                    meta.clone(),
                    data.clone(),
                    false,
                    t.prefix.clone()
                ))),
                probe: Box::new(|| panic!("no ARM")),
                usages: Box::new(|| panic!("unexpected quota check")),
            })
            .is_ok()
    );
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let mut pair =
        ["tenant-one", "tenant-two"].map(|name| issue_running(&mut rest, d.clone(), name));
    pair.sort_by(|a, b| a.0.operation_id.cmp(&b.0.operation_id));
    let [(first, _), (second, request)] = pair;
    let install = |kind: &str, intent: &Intent, doc: &Value| {
        let path = dir
            .path()
            .join(format!("tenant-{kind}-{}.json", intent.operation_id));
        fs::write(&path, doc.to_string()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    };
    let mut grant = publication_decision(&second, &request);
    grant.as_object_mut().unwrap().remove("watch_transfer");
    install("publication", &first, &grant);
    install("publication", &second, &grant);
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_publication_invalid"
    );
    watch.poll(&d, Some(&log)).unwrap();
    let review =
        bootstrap_writer::publication_review(&d, &second, &second.principal, StatusReview::Seed)
            .unwrap();
    install(
        "transfer",
        &second,
        &transfer_decision(&second, &review["acknowledgement"]),
    );
    assert_eq!(
        bootstrap_writer::publication_review(&d, &second, &second.principal, StatusReview::Writer)
            .unwrap_err()
            .code,
        "writer_review_unbound"
    );
    for _ in 0..4 {
        watch.poll(&d, Some(&log)).unwrap();
    }
    assert_eq!(d.ops.journal(&first.operation_id).unwrap().steps.len(), 1);
    assert_eq!(d.ops.journal(&second.operation_id).unwrap().steps.len(), 2);
    assert_eq!(log.tail(20).unwrap().len(), 1);
}

#[test]
fn watched_publication_needs_private_current_consent_and_separate_transfer() {
    use bootstrap_writer::PublicationWatch;
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let admin = open(&rest.memory, dir.path());
    let (intent, input) = issue(&mut rest, admin, "watched");
    let op = &intent.operation_id;
    let mut d = with_publication_watch(open(&rest.memory, dir.path()));
    let log = audit::Log::open(dir.path()).unwrap();
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    let connect = {
        let meta = meta.clone();
        let data = data.clone();
        move |t: &Target| {
            Ok(Sets::new(
                meta.clone(),
                data.clone(),
                false,
                t.prefix.clone(),
            ))
        }
    };
    assert!(
        d.loopback
            .set(bootstrap_writer::Loopback {
                connect: Box::new(connect),
                probe: Box::new(|| panic!("no ARM")),
                usages: Box::new(|| panic!("unexpected quota check")),
            })
            .is_ok()
    );
    let path = dir.path().join(format!("tenant-publication-{op}.json"));
    let saved = path.with_extension("saved");
    let decision = publication_decision(&intent, &input);
    let write = |doc: &Value| {
        fs::write(&path, doc.to_string()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    };
    let before = d.ops.read_journal(op).unwrap();
    let mut watch = PublicationWatch::default();
    watch.poll(&d, Some(&log)).unwrap();
    write(&decision);
    d.writer_publications.as_mut().unwrap().watch = false;
    watch.poll(&d, Some(&log)).unwrap();
    d.writer_publications.as_mut().unwrap().watch = true;
    d.installer_delivery_approvals
        .insert(op.clone(), intent.request_digest.clone());
    watch.poll(&d, Some(&log)).unwrap();
    d.installer_delivery_approvals.clear();
    let mut renewal = input.clone();
    renewal["step"] = json!({"kind":"renew_pending","acknowledgement":{
        "report_id":"b".repeat(64),"expected_epoch":"1","expected_revision":"a".repeat(32)
    }});
    d.writer_renewals = Some((
        "controller".into(),
        BTreeMap::from([(
            op.clone(),
            bootstrap_writer::Renewal::new(serde_json::from_value(renewal).unwrap()).unwrap(),
        )]),
    ));
    watch.poll(&d, Some(&log)).unwrap();
    d.writer_renewals = None;
    d.writer_publications
        .as_mut()
        .unwrap()
        .approvals
        .insert(op.clone(), publication(&input));
    watch.poll(&d, Some(&log)).unwrap();
    d.writer_publications.as_mut().unwrap().approvals.clear();
    assert!(PublicationWatch::default().poll(&d, None).is_err());
    let invalid = || {
        assert_eq!(
            PublicationWatch::default()
                .poll(&d, Some(&log))
                .unwrap_err()
                .code,
            "local_writer_publication_invalid"
        )
    };
    fs::rename(&path, &saved).unwrap();
    std::os::unix::fs::symlink(&saved, &path).unwrap();
    invalid();
    fs::remove_file(&path).unwrap();
    fs::hard_link(&saved, &path).unwrap();
    invalid();
    fs::remove_file(&saved).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    invalid();
    write(&decision);
    fs::write(
        &path,
        format!("{{\"request\":null,{}", &decision.to_string()[1..]),
    )
    .unwrap();
    invalid();
    fs::write(&path, " ".repeat(4097)).unwrap();
    invalid();
    for (field, wrong) in [
        ("schema", json!("other")),
        ("operation_id", json!("b".repeat(32))),
        ("tenant_id", json!("wrong")),
        ("principal", json!("wrong")),
        ("accept_unknown_loss", json!(true)),
        ("watch_transfer", json!("true")),
    ] {
        let mut bad = decision.clone();
        bad[field] = wrong;
        write(&bad);
        invalid();
    }
    let mut bad = decision.clone();
    bad["request"]["policy"]["target"]["client_id"] =
        json!(d.writer_publications.as_ref().unwrap().controller);
    write(&bad);
    invalid();
    bad = decision.clone();
    bad["request"]["step"] = json!({"kind":"publish_pending"});
    write(&bad);
    invalid();
    assert!(watch.poll(&d, Some(&log)).is_err());
    write(&decision);
    watch.poll(&d, Some(&log)).unwrap();
    assert_eq!(d.ops.read_journal(op).unwrap(), before);
    assert!(log.tail(20).unwrap().is_empty());
    fs::remove_file(&path).unwrap();
    watch.poll(&d, Some(&log)).unwrap();
    write(&decision);
    let replaced = path.clone();
    let other = saved.clone();
    meta.hook(Op::Get, "", move || {
        fs::rename(&replaced, &other).unwrap();
        fs::copy(other, replaced).unwrap();
    });
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_publication_invalid"
    );
    assert_eq!(d.ops.read_journal(op).unwrap(), before);
    let withdrawn = path.clone();
    rest.memory
        .hook(Op::Put, &d.ops.name(op, "journal.json"), move || {
            fs::remove_file(withdrawn).unwrap();
        });
    assert_eq!(
        PublicationWatch::default()
            .poll(&d, Some(&log))
            .unwrap_err()
            .code,
        "local_writer_publication_invalid"
    );
    assert_eq!(
        d.ops.journal(op).unwrap().steps[1].outcome,
        StepOutcome::Uncertain {}
    );
    assert!(meta.names().is_empty() && data.names().is_empty());
    assert!(d.ops.binding(op).unwrap().is_none());
    fs::rename(&saved, &path).unwrap();
    let mut watch = PublicationWatch::default();
    watch.poll(&d, Some(&log)).unwrap();
    let reviewed =
        bootstrap_writer::publication_review(&d, &intent, &intent.principal, StatusReview::Seed)
            .unwrap();
    let published = d.ops.read_journal(op).unwrap();
    assert_eq!(published.0.steps.len(), 2);
    let transfer = dir.path().join(format!("tenant-transfer-{op}.json"));
    fs::write(
        &transfer,
        transfer_decision(&intent, &reviewed["acknowledgement"]).to_string(),
    )
    .unwrap();
    fs::set_permissions(&transfer, fs::Permissions::from_mode(0o600)).unwrap();
    let preview =
        |actor| bootstrap_writer::publication_review(&d, &intent, actor, StatusReview::Writer);
    assert!(
        preview(&intent.principal).is_err(),
        "a review cannot execute a pending decision"
    );
    assert_eq!(d.ops.read_journal(op).unwrap(), published);
    fs::write(&path, serde_json::to_string_pretty(&decision).unwrap()).unwrap();
    assert_eq!(
        watch.poll(&d, Some(&log)).unwrap_err().code,
        "local_writer_publication_invalid"
    );
    write(&decision);
    watch.poll(&d, Some(&log)).unwrap();
    assert_eq!(d.ops.read_journal(op).unwrap(), published);
    fs::remove_file(&path).unwrap();
    assert_eq!(
        bootstrap_writer::publication_review(&d, &intent, &intent.principal, StatusReview::Seed)
            .unwrap_err()
            .code,
        "seed_review_unbound"
    );
    write(&decision);
    let mut resumed = PublicationWatch::default();
    resumed.poll(&d, Some(&log)).unwrap();
    resumed.poll(&d, Some(&log)).unwrap();
    let settled = d.ops.read_journal(op).unwrap();
    let control = d.objects.read().unwrap().1;
    let inventory = || (rest.memory.names(), meta.names(), data.names());
    let before = inventory();
    assert_eq!(
        preview("another-admin").unwrap_err().code,
        "writer_review_unbound"
    );
    let expected = preview(&intent.principal).unwrap();
    assert_eq!(expected["deployable"], false);
    let configuration = dir.path().join(format!("tenant-configuration-{op}.json"));
    let doc = configuration_decision(
        &intent,
        &decision.to_string(),
        &fs::read_to_string(&transfer).unwrap(),
        &expected,
    );
    fs::write(&configuration, doc.to_string()).unwrap();
    fs::set_permissions(&configuration, fs::Permissions::from_mode(0o600)).unwrap();
    resumed.poll(&d, Some(&log)).unwrap();
    assert!(
        d.ops
            .get(&d.ops.name(op, "successor-approval.json"))
            .unwrap()
            .is_none(),
        "transfer opt-in is not configuration consent"
    );
    for (file, error) in [
        (&transfer, "local_writer_transfer_invalid"),
        (&path, "local_writer_publication_invalid"),
    ] {
        let replaced = file.clone();
        data.hook(Op::Get, "", move || {
            let saved = replaced.with_extension("previous");
            fs::rename(&replaced, &saved).unwrap();
            fs::copy(saved, replaced).unwrap();
        });
        assert_eq!(preview(&intent.principal).unwrap_err().code, error);
    }
    assert_eq!(preview(&intent.principal).unwrap(), expected);
    let mut wrong = decision.clone();
    wrong["request"]["request_digest"] = json!("a".repeat(64));
    write(&wrong);
    assert_eq!(
        preview(&intent.principal).unwrap_err().code,
        "writer_review_unbound"
    );
    write(&decision);
    let trust = d.ops.name(op, "reader-trust.json");
    let pin = rest.memory.raw(&trust).unwrap();
    rest.memory.remove(&trust);
    assert!(preview(&intent.principal).is_err());
    assert!(
        rest.memory.raw(&trust).is_none(),
        "review cannot repair trust"
    );
    rest.memory.set_raw(&trust, &pin);
    fs::remove_file(&transfer).unwrap();
    assert_eq!(
        preview(&intent.principal).unwrap_err().code,
        "writer_review_unbound"
    );
    assert_eq!(d.ops.read_journal(op).unwrap(), settled);
    assert_eq!(d.objects.read().unwrap().1, control);
    assert_eq!(inventory(), before);
}

#[test]
fn local_transfer_requires_private_exact_consent_even_on_interrupted_replay() {
    use bootstrap_writer::TransferWatch;
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let admin = open(&rest.memory, dir.path());
    let (intent, input) = issue(&mut rest, admin, "local");
    let op = &intent.operation_id;
    let mut d = with_publication(open(&rest.memory, dir.path()), op, &input);
    let log = audit::Log::open(dir.path()).unwrap();
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    let connect =
        |target: &Target| Sets::new(meta.clone(), data.clone(), false, target.prefix.clone());
    let result = bootstrap_writer::execute(&d, None, op, input.to_string().as_bytes(), |t| {
        Ok(connect(t))
    })
    .unwrap();
    let decision = transfer_decision(&intent, &result["bootstrap"]["acknowledgement"]);
    let path = dir.path().join(format!("tenant-transfer-{op}.json"));
    let saved = path.with_extension("saved");
    let write = |doc: &Value| {
        fs::write(&path, doc.to_string()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    };
    write(&decision);
    let before = d.ops.read_journal(op).unwrap();
    let no_archive = |_: &Target| -> Result<Sets, ApiError> { panic!("no archive access") };
    assert_eq!(
        bootstrap_writer::publication_review(&d, &intent, &intent.principal, StatusReview::Writer)
            .unwrap_err()
            .code,
        "writer_review_unbound"
    );
    assert!(
        TransferWatch::default()
            .poll(&d, Some(&log), op, no_archive)
            .is_err()
    );
    d.writer_publications
        .as_mut()
        .unwrap()
        .local_transfers
        .insert(op.clone());
    assert!(
        TransferWatch::default()
            .poll(&d, None, op, no_archive)
            .is_err()
    );
    let invalid = || {
        assert_eq!(
            TransferWatch::default()
                .poll(&d, Some(&log), op, no_archive)
                .unwrap_err()
                .code,
            "local_writer_transfer_invalid"
        )
    };
    fs::rename(&path, &saved).unwrap();
    assert!(
        !TransferWatch::default()
            .poll(&d, Some(&log), op, no_archive)
            .unwrap()
    );
    std::os::unix::fs::symlink(&saved, &path).unwrap();
    invalid();
    fs::remove_file(&path).unwrap();
    fs::hard_link(&saved, &path).unwrap();
    invalid();
    fs::remove_file(&saved).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    invalid();
    fs::write(&path, "{").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    invalid();
    for epoch in [json!(1), json!("01"), json!("2")] {
        let mut wrong = decision.clone();
        wrong["acknowledgement"]["expected_epoch"] = epoch;
        write(&wrong);
        invalid();
    }
    write(&decision);
    fs::write(&path, format!("{decision}{}", " ".repeat(4096))).unwrap();
    invalid();
    fs::write(
        &path,
        decision
            .to_string()
            .replacen('{', r#"{"accept_unknown_loss":true,"#, 1),
    )
    .unwrap();
    invalid();
    for (field, wrong) in [
        ("principal", json!("another-admin")),
        ("tenant_id", json!("another-tenant")),
        ("operation_id", json!("a".repeat(32))),
        ("request_digest", json!("a".repeat(64))),
        ("accept_unknown_loss", json!(false)),
        ("policy", input["policy"].clone()),
        ("acknowledgement", json!({})),
    ] {
        let mut changed = decision.clone();
        changed[field] = wrong;
        write(&changed);
        invalid();
    }
    let run = || TransferWatch::default().poll(&d, Some(&log), op, |t| Ok(connect(t)));
    let mut watch = TransferWatch::default();
    for (field, value) in [
        ("report_id", "a".repeat(64)),
        ("expected_revision", "b".repeat(32)),
    ] {
        let mut stale = decision.clone();
        stale["acknowledgement"][field] = json!(value);
        write(&stale);
        assert!(watch.poll(&d, Some(&log), op, |t| Ok(connect(t))).is_err());
        let events = log.tail(20).unwrap();
        assert!(!watch.poll(&d, Some(&log), op, no_archive).unwrap());
        write(&decision);
        assert!(!watch.poll(&d, Some(&log), op, no_archive).unwrap());
        assert_eq!(log.tail(20).unwrap(), events);
        fs::remove_file(&path).unwrap();
        assert!(!watch.poll(&d, Some(&log), op, no_archive).unwrap());
    }
    write(&decision);
    let trust = d.ops.name(op, "reader-trust.json");
    let pin = rest.memory.raw(&trust).unwrap();
    rest.memory.remove(&trust);
    assert!(watch.poll(&d, Some(&log), op, no_archive).is_err());
    assert!(rest.memory.raw(&trust).is_none());
    rest.memory.set_raw(&trust, &pin);
    let replaced = path.clone();
    let original = saved.clone();
    data.hook(Op::Get, "", move || {
        fs::rename(&replaced, &original).unwrap();
        fs::copy(original, replaced).unwrap();
    });
    assert_eq!(run().unwrap_err().code, "local_writer_transfer_invalid");
    assert_eq!(d.ops.read_journal(op).unwrap(), before);
    let changed = path.clone();
    let reformatted = serde_json::to_string_pretty(&decision).unwrap();
    data.hook(Op::Get, "", move || {
        fs::write(changed, reformatted).unwrap()
    });
    assert_eq!(run().unwrap_err().code, "local_writer_transfer_invalid");
    assert_eq!(d.ops.read_journal(op).unwrap(), before);
    write(&decision);
    let withdrawn = path.clone();
    rest.memory
        .hook(Op::Put, &d.ops.name(op, "journal.json"), move || {
            fs::remove_file(withdrawn).unwrap();
        });
    assert_eq!(run().unwrap_err().code, "local_writer_transfer_invalid");
    assert!(!run().unwrap());
    assert!(
        d.publish_candidate(op, |_, _, _, _| panic!("cannot republish"))
            .unwrap()
    );
    assert_eq!(
        d.ops.journal(op).unwrap().steps[2].outcome,
        StepOutcome::Uncertain {}
    );
    assert!(!meta.names().iter().any(|n| n.ends_with(guard::OBJECT)));
    fs::rename(&saved, &path).unwrap();
    let control = rest.memory.clone();
    transfer_verbs::on_phase_two_write(&rest.memory, "reconciling", move |_| {
        control.fault(Op::Put, "failover-operations/", Fault::Refuse, 0, 1);
    });
    assert!(run().is_err());
    let target: Target = serde_json::from_value(input["policy"]["target"].clone()).unwrap();
    let authority = || connect(&target).read_authority().unwrap().unwrap();
    let dispatched = authority();
    assert_eq!(dispatched.record.epoch, 2);
    drop(d);
    let mut d = with_publication(open(&rest.memory, dir.path()), op, &input);
    d.writer_publications
        .as_mut()
        .unwrap()
        .local_transfers
        .insert(op.clone());
    assert!(
        d.publish_candidate(op, |_, _, _, _| panic!("cannot republish after E2"))
            .unwrap()
    );
    let run = || TransferWatch::default().poll(&d, Some(&log), op, |t| Ok(connect(t)));
    assert!(run().unwrap());
    let sealed = authority();
    let journal = d.ops.read_journal(op).unwrap();
    assert_eq!(sealed.record, dispatched.record);
    assert!(run().unwrap());
    let stores = (meta.clone(), data.clone());
    assert!(
        d.loopback
            .set(bootstrap_writer::Loopback {
                connect: Box::new(move |t| Ok(Sets::new(
                    stores.0.clone(),
                    stores.1.clone(),
                    false,
                    t.prefix.clone()
                ))),
                probe: Box::new(|| panic!("no probe during review")),
                usages: Box::new(|| panic!("unexpected quota check")),
            })
            .is_ok()
    );
    let d = Arc::new(d);
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(d.clone()));
    let admin = dir.path().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let route = format!("/v1/admin/tenant-deployment-operations/{op}?writer_review=true");
    let review = || rt.block_on(rest.call("GET", &route, None));
    let (status, response) = review();
    assert_eq!(status, StatusCode::OK, "{}", response["error"]);
    assert_eq!(
        response["writer_review"]["authority_revision"],
        sealed.record.revision
    );
    assert_eq!(authority(), sealed);
    assert_eq!(d.ops.read_journal(op).unwrap(), journal);
    let memory = rest.memory.clone();
    let name = d.ops.name(op, "journal.json");
    data.hook(Op::Get, "", move || {
        memory.set_raw(&name, &memory.raw(&name).unwrap());
    });
    let (status, stale) = review();
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(stale["error"]["code"], "writer_review_stale");
    assert!(stale.get("writer_review").is_none());
    assert!(reserved_create(&rest.snapshot(), &intent));
    assert!(rest.snapshot().record_for(&intent.tenant_id).is_none());
    assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
}

fn issue(rest: &mut Fixture, mut d: Deployments, name: &str) -> (Intent, Value) {
    d.auto_seed_installer = true;
    issue_running(rest, Arc::new(d), name)
}

fn issue_running(rest: &mut Fixture, d: Arc<Deployments>, name: &str) -> (Intent, Value) {
    let (intent, input, _) = issue_with_validator(rest, d, name);
    (intent, input)
}

fn issue_with_validator(
    rest: &mut Fixture,
    d: Arc<Deployments>,
    name: &str,
) -> (Intent, Value, String) {
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(d.clone()));
    let admin = d.locked_admin.as_ref().unwrap().0.clone();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let op = &if d.dedicated_aca_profiles.is_empty() {
        let op = Operations::operation_id("admin_token", name);
        let mut input = request_for("admin_token", name, |p| {
            bound_installer(p, &op);
            installer_share(p, name, "account", name, false);
        });
        input["request"]["name"] = json!(name);
        let (status, created) = rt.block_on(rest.call(
            "POST",
            "/v1/admin/tenant-deployments?reader_trust=true",
            Some(input),
        ));
        assert_eq!(status, StatusCode::ACCEPTED, "{created}");
        assert!(created["reader_trust"].is_object());
        op
    } else {
        rt.block_on(dedicated::issue(rest))
    };
    let intent = d.ops.load(op).unwrap().intent;
    let quote = rt.block_on(rest.status(op));
    let (status, issued) = rt.block_on(rest.action(
        &quote,
        "issue-credentials",
        "issue",
        json!({
            "grant":{"name":"validator","operations":["read"],"expires_unix_ms":now()+DAY}
        }),
    ));
    assert_eq!(status, StatusCode::OK, "{}", issued["error"]);
    let validator = id_of(issued["token"].as_str().unwrap());
    let mut input = json!({
        "request_digest": quote["request_digest"],
        "expected_lifecycle_generation": quote["lifecycle_generation"],
        "validator":validator,"ack_irreversible":true,"step":{"kind":"publish"},
        "policy":{
            "target":{"account":"contosoarchive","container":"sets","coordination_container":"coordination",
                "prefix":format!("tenants/{name}/"),"client_id":linked(1).writer_identities[0].client_id},
            "enabled":true,"drill_every":0,"archive":{"enabled":true},
            "disposable_writer":{"max_unarchived_commits":8,"max_unarchived_bytes":1048576}
        }
    });
    let refuse = |value: &Value| {
        bootstrap_writer::execute(&d, None, op, value.to_string().as_bytes(), |_| {
            panic!("unexpected archive connection")
        })
        .unwrap_err()
    };
    assert_eq!(refuse(&input).code, "credential_delivery_unacknowledged");
    assert_eq!(
        publication(&input)
            .publish(&d, None, op, |_| panic!(
                "unacknowledged archive connection"
            ))
            .unwrap_err()
            .code,
        "credential_delivery_unacknowledged"
    );
    let quote = rt.block_on(rest.status(op));
    let (status, accepted) = rt.block_on(rest.action(
        &quote,
        "acknowledge-delivery",
        "ack",
        json!({"delivery_generation":1,"credential_id":validator}),
    ));
    assert_eq!(status, StatusCode::OK, "{}", accepted["error"]);
    let before = d.ops.journal(op).unwrap();
    for (field, wrong) in [
        ("ack_irreversible", json!(false)),
        ("request_digest", json!(sha256_hex(b"another"))),
        ("step", json!({"kind":"publish","acknowledgement":{}})),
        ("step", json!({"kind":"publish_paired"})),
        ("step", json!({"kind":"review_paired"})),
        ("step", json!({"kind":"review_writer_paired"})),
        ("step", json!({"kind":"review_capacity_paired"})),
        (
            "step",
            json!({"kind":"review_sizing_paired","compute":true}),
        ),
        ("step", json!({"kind":"approve_writer_paired"})),
        ("step", json!({"kind":"transfer_paired"})),
        ("step", json!({"kind":"transfer"})),
        (
            "step",
            json!({"kind":"transfer","acknowledgement":{"expected_epoch":1,"expected_revision":"r","report_id":"x"}}),
        ),
    ] {
        let previous = std::mem::replace(&mut input[field], wrong);
        assert_eq!(refuse(&input).code, "operation_request_invalid");
        input[field] = previous;
    }
    assert_eq!(d.ops.journal(op).unwrap(), before);
    rest.app = Router::new();
    (intent, input, issued["token"].as_str().unwrap().to_owned())
}

const DOMAIN: &str = "blue-1.westus2.azurecontainerapps.io";

fn successor_app(intent: &Intent, plan: &Value) -> Value {
    let name = aca::bound_app_name(&intent.operation_id, "writer").unwrap();
    let body = &plan["body"];
    let mut app = body.clone();
    app["id"] = plan["app_resource_id"].clone();
    app["type"] = json!("Microsoft.App/containerApps");
    app["tags"] = json!({(aca::OWNER_TAG):format!("{}:{}", aca::OWNER_TAG, intent.tenant_id)});
    app["properties"]["configuration"]["ingress"]["fqdn"] =
        json!(format!("{name}.internal.{DOMAIN}"));
    app["properties"]["latestRevisionName"] = json!(format!("{name}--first"));
    app["properties"]["latestReadyRevisionName"] = json!(format!("{name}--first"));
    let template = &body["properties"]["template"];
    let mut names = vec![json!({"name":template["containers"][0]["env"][4]["secretRef"]})];
    for volume in &template["volumes"].as_array().unwrap()[1..] {
        for projection in volume["secrets"].as_array().unwrap() {
            names.push(json!({"name":projection["secretRef"]}));
        }
    }
    assert_eq!(names.len(), 8);
    names.reverse();
    app["properties"]["configuration"]["secrets"] = json!(names);
    app
}

fn check_successor_origin(intent: &Intent, plan: &Value) {
    use crate::server::tenant_provisioning::arm;
    let mut app = successor_app(intent, plan);
    let names = app["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap()
        .clone();
    let observe =
        |app: &Value| arm::record_writer_origin(intent, &plan["body"], app, DOMAIN).is_some();
    assert!(observe(&app));
    let current = successor_revision(&app);
    let inventory =
        |revisions| arm::record_successor_inventory(intent, &plan["body"], &app, revisions);
    assert!(inventory(vec![current.clone()]).is_some());
    assert!(inventory(vec![]).is_none());
    let mut old = current.clone();
    old["name"] = json!(format!(
        "{}--old",
        aca::bound_app_name(&intent.operation_id, "writer").unwrap()
    ));
    assert!(inventory(vec![old.clone()]).is_none());
    assert!(inventory(vec![current.clone(), old.clone()]).is_none());
    old["properties"]["active"] = json!(false);
    assert!(inventory(vec![current.clone(), old.clone()]).is_none());
    old["properties"]["replicas"] = json!(0);
    assert!(inventory(vec![current.clone(), old]).is_some());
    for replicas in [0, 2] {
        let mut changed = current.clone();
        changed["properties"]["replicas"] = json!(replicas);
        assert!(inventory(vec![changed]).is_none());
    }
    let mut drift = current.clone();
    drift["properties"]["template"]["containers"][0]["env"][4]["value"] = json!("override");
    assert!(inventory(vec![drift]).is_none());
    let mut defaults = app.clone();
    defaults["properties"]["workloadProfileName"] = json!("Consumption");
    defaults["properties"]["template"]["containers"][0]["resources"]["ephemeralStorage"] =
        json!("2Gi");
    defaults["properties"]["configuration"]["secrets"][0]["value"] = Value::Null;
    assert!(observe(&defaults));
    assert!(
        arm::record_successor_inventory(intent, &plan["body"], &defaults, vec![current.clone()])
            .is_some()
    );
    for (key, value) in [
        ("workloadProfileName", json!("D4")),
        ("WorkloadProfileName", json!("Consumption")),
        ("workloadProfileName", Value::Null),
    ] {
        let mut changed = defaults.clone();
        changed["properties"][key] = value.clone();
        assert!(!observe(&changed), "writer app {key}: {value}");
        let mut changed = current.clone();
        changed["properties"][key] = value;
        assert!(inventory(vec![changed]).is_none(), "writer revision {key}");
    }
    for (key, value) in [
        ("EphemeralStorage", json!("2Gi")),
        ("CPU", json!(0.25)),
        ("Memory", json!("0.5Gi")),
    ] {
        let mut changed = defaults.clone();
        changed["properties"]["template"]["containers"][0]["resources"][key] = value;
        assert!(!observe(&changed), "writer resource {key}");
        assert!(inventory(vec![successor_revision(&changed)]).is_none());
    }
    for i in 0..names.len() {
        let mut missing = app.clone();
        missing["properties"]["configuration"]["secrets"]
            .as_array_mut()
            .unwrap()
            .remove(i);
        assert!(!observe(&missing), "missing writer secret {i}");
    }
    for extra in [names[0].clone(), json!({"name":"unreviewed"})] {
        let mut changed = app.clone();
        changed["properties"]["configuration"]["secrets"]
            .as_array_mut()
            .unwrap()
            .push(extra);
        assert!(!observe(&changed));
    }
    for (path, value) in [
        (
            "/properties/configuration/secrets/0",
            json!({"name":names[0]["name"],"value":"unexpected"}),
        ),
        ("/properties/configuration/secrets", Value::Null),
        ("/properties/configuration/secrets/0/name", json!("other")),
        (
            "/properties/template/containers/0/env/1/value",
            json!("wrong-app"),
        ),
        (
            "/properties/template/volumes/2/secrets/0/secretRef",
            json!("other"),
        ),
    ] {
        let mut changed = app.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(!observe(&changed));
    }
    let mut changed = app.clone();
    changed["properties"]["template"]["initContainers"] = json!([{"name":"extra"}]);
    assert!(!observe(&changed));
    let mut changed = app.clone();
    changed["properties"]["template"]["containers"][0]["ENV"] = json!([]);
    assert!(!observe(&changed));
    app["properties"]["template"]["containers"][0]["env"][4]["value"] = json!("unexpected");
    assert!(!observe(&app));
}

fn successor_revision(app: &Value) -> Value {
    json!({"name":app["properties"]["latestReadyRevisionName"],
        "properties":{"active":true, "replicas":1, "template":app["properties"]["template"]}})
}

fn local_sets(target: &Target) -> Result<Sets, ApiError> {
    use crate::server::cloud_backup::azure;
    let key = std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap();
    azure::connect_with(
        &delivery::installer_process::local(target.clone()),
        Some(base64::prelude::BASE64_STANDARD.decode(key).unwrap()),
        azure::IdentitySource::Imds,
    )
}

#[allow(clippy::too_many_arguments)]
fn check_successor_https<R>(
    d: &Arc<Deployments>,
    intent: &Intent,
    input: &Value,
    plan: &Value,
    service: &crate::server::Service,
    mount: &std::path::Path,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    mut pending_watch: Option<bootstrap_writer::PublicationWatch>,
    approve_reader: impl FnOnce() -> R,
    activate_copy: impl FnOnce((Proof, Route), R) -> activation::Dispatched,
) -> Option<activation::Dispatched> {
    use crate::server::{
        GatewayTrust, GatewayTrustConfig,
        tenant_provisioning::{aca::evidence::https, arm},
    };
    use seed::custody::{first_writer::Probe, runtime};
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let op = &intent.operation_id;
    let tenant = &intent.tenant_id;
    let app = successor_app(intent, plan);
    let host = app["properties"]["configuration"]["ingress"]["fqdn"]
        .as_str()
        .unwrap();
    let control =
        serde_json::from_slice(&fs::read(mount.join("control-target.json")).unwrap()).unwrap();
    let (store, prefix) = connect(&control).unwrap().coordination();
    let object = format!("{prefix}{}", runtime::CONTROL_OBJECT);
    let publisher =
        projection::Publisher::new(d.objects.clone(), store.clone(), &object, runtime::S_CTL_MS)
            .unwrap();
    let scratch = seed_tests::private_dir();
    let file = scratch.path().join("trust.json");
    // Relocate the verifier and expand the test store's prefix in a copy,
    // never editing the projected mount the configured writer reports.
    let mut config: Value =
        serde_json::from_slice(&fs::read(mount.join("trust.json")).unwrap()).unwrap();
    assert_eq!(
        config["control_projection"]["store"]["object"],
        runtime::CONTROL_OBJECT
    );
    config["control_projection"]["store"]["object"] = json!(object);
    config["public_key_bundle_file"] = json!(mount.join("public-keys.json"));
    fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
    let bytes = serde_json::to_vec(input).unwrap();
    let pending_step = |kind: &str| {
        let mut request = input.clone();
        request["step"]["kind"] = json!(kind);
        bootstrap_writer::execute(
            d,
            None,
            op,
            &serde_json::to_vec(&request).unwrap(),
            &connect,
        )
    };
    assert!(
        pending_step("publish_pending").is_err(),
        "no bootstrap after claim"
    );
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Valid,
        Activate,
        Moved(usize),
        OtherReplica,
        Restarted(usize),
        Paused(usize),
        Revision,
        Overlong,
        Denied,
        Ready(&'static str),
        Listing,
        Renewed,
        Withdrawn,
    }
    let mut capture = std::cell::OnceCell::new();
    let mut approve = Some(approve_reader);
    let mut approved = None;
    let mut activate = Some(activate_copy);
    let mut sent = None;
    for case in [
        Case::OtherReplica,
        Case::Restarted(2),
        Case::Restarted(3),
        Case::Paused(1),
        Case::Paused(2),
        Case::Paused(3),
        Case::Valid,
        Case::Activate,
        Case::Moved(2),
        Case::Moved(3),
        Case::Revision,
        Case::Overlong,
        Case::Denied,
        Case::Ready("claim_receipt_sha256"),
        Case::Ready("secret_projection"),
        Case::Ready("witness_revision"),
        Case::Listing,
        Case::Renewed,
        Case::Withdrawn,
    ] {
        let witness = pending_step("renew_pending").unwrap();
        let witness = &witness["bootstrap"];
        assert_eq!(witness["stage"], "pending_renewed");
        assert_eq!(witness["activated"], false);
        assert_eq!(witness["deployable"], false);
        let version = store.get(&object, 65_536).unwrap().etag;
        let trust = GatewayTrust::start_projection_on(
            GatewayTrustConfig::read(&file).unwrap(),
            store.clone(),
            None,
        )
        .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let reads = calls.clone();
        let router = crate::server::routes(service.clone().with_gateway_trust(&trust)).layer(
            axum::middleware::from_fn(
                move |req: axum::extract::Request, next: axum::middleware::Next| {
                    let calls = calls.clone();
                    async move {
                        let listing = req.uri().path() == "/v1/collections";
                        if listing
                            && req
                                .headers()
                                .contains_key(crate::server::principal_envelope::HEADER)
                        {
                            calls.fetch_add(1, Ordering::SeqCst);
                            if case == Case::Denied {
                                return axum::http::Response::builder()
                                    .status(403)
                                    .body(axum::body::Body::empty())
                                    .unwrap();
                            }
                        }
                        let response = next.run(req).await;
                        let field = match (case, listing) {
                            (Case::Ready(field), false) => field,
                            (Case::Listing, true) => "claim_receipt_sha256",
                            _ => return response,
                        };
                        assert_eq!(response.status(), StatusCode::OK);
                        let (mut parts, body) = response.into_parts();
                        let mut value: Value = serde_json::from_slice(
                            &axum::body::to_bytes(body, 65_536).await.unwrap(),
                        )
                        .unwrap();
                        value[field] = match field {
                            "witness_revision" => json!(value[field].as_u64().unwrap() + 1),
                            "secret_projection" => {
                                let mut changed = value[field].clone();
                                changed["projection_sha256"] = json!("0".repeat(64));
                                changed
                            }
                            _ => json!("0".repeat(64)),
                        };
                        parts.headers.remove(axum::http::header::CONTENT_LENGTH);
                        axum::http::Response::from_parts(
                            parts,
                            axum::body::Body::from(serde_json::to_vec(&value).unwrap()),
                        )
                    }
                },
            ),
        );
        let site = https::fixture::Site::start(host, router);
        let http = site.trust(https::builder(), host).build().unwrap();
        if case == Case::Valid {
            assert_eq!(
                http.get(format!("https://{host}/v1/collections"))
                    .send()
                    .unwrap()
                    .status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let origins = Cell::new(0);
        let paused = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let clock = if matches!(case, Case::Paused(_)) {
            let paused = paused.clone();
            let wall = crate::server::serve_mode::unix_ms();
            arm::Clock::for_test(move || {
                let elapsed = if paused.load(Ordering::SeqCst) {
                    runtime::S_CTL_MS
                } else {
                    0
                };
                Some((wall, std::time::Duration::from_millis(elapsed)))
            })
        } else {
            arm::Clock::default()
        };
        let result = bootstrap_writer::execute_over(d, None, op, &bytes, &connect, None, || {
            Ok(Probe {
                http,
                clock,
                capture: (case == Case::Activate).then_some(&capture),
                origin: Box::new(|id, owner, body| {
                    assert_eq!(id, plan["app_resource_id"]);
                    assert_eq!(owner, format!("{}:{tenant}", aca::OWNER_TAG));
                    assert_eq!(*body, plan["body"]);
                    origins.set(origins.get() + 1);
                    let mut live = app.clone();
                    if case == Case::Revision {
                        live["properties"]["latestRevisionName"] = json!("unready--revision");
                    }
                    if case == Case::Overlong {
                        let name =
                            format!("{}--{}", host.split('.').next().unwrap(), "a".repeat(128));
                        live["properties"]["latestRevisionName"] = json!(name);
                        live["properties"]["latestReadyRevisionName"] = json!(name);
                    }
                    if origins.get() == 2 && case == Case::Renewed {
                        let seed = seed::published(&d.ops, d.handoff().unwrap(), op).unwrap();
                        let pending = projection::Pending {
                            operation_id: op.clone(),
                            audience: runtime::audience(tenant),
                            lineage: seed.receipt.lineage,
                            validator: input["validator"].as_str().unwrap().into(),
                        };
                        publisher
                            .renew_pending(tenant, &pending, now, |_| Ok(()))
                            .unwrap();
                    }
                    if origins.get() == 3 && case == Case::Withdrawn {
                        publisher.publish(tenant, None, now).unwrap();
                    }
                    let domain = if case == Case::Moved(origins.get()) {
                        live["properties"]["configuration"]["ingress"]["fqdn"] =
                            json!(host.replace("blue-1", "blue-2"));
                        "blue-2.westus2.azurecontainerapps.io"
                    } else {
                        DOMAIN
                    };
                    let found = arm::record_writer_origin(intent, body, &live, domain)?;
                    let inventory = arm::record_successor_inventory(
                        intent,
                        body,
                        &found,
                        vec![successor_revision(&live)],
                    )?;
                    let name = if case == Case::OtherReplica {
                        "other"
                    } else {
                        "writer-local"
                    };
                    let replica = arm::record_successor_replica(
                        id,
                        body,
                        &inventory,
                        name,
                        case == Case::Restarted(origins.get()),
                    )?;
                    if case == Case::Paused(origins.get()) {
                        paused.store(true, Ordering::SeqCst);
                    }
                    Some((found, inventory, replica))
                }),
            })
        });
        if case == Case::Valid {
            let http = site.trust(https::builder(), host).build().unwrap();
            let intended = intent.clone();
            let live = app.clone();
            let weak = Arc::downgrade(d);
            assert!(
                d.loopback
                    .set(bootstrap_writer::Loopback {
                        connect: Box::new(local_sets),
                        usages: Box::new(|| Box::new(Meter {
                            environment: STORAGE.split_once("/storages/").unwrap().0.into(),
                            current: Box::new(|| panic!("no quota GET after claim")),
                        })),
                        probe: Box::new(move || {
                            let intended = intended.clone();
                            let live = live.clone();
                            let controller = weak.upgrade().unwrap();
                            Probe {
                                http: http.clone(),
                                clock: arm::Clock::default(),
                                capture: None,
                                origin: Box::new(move |id, _, body| {
                                    let lock =
                                        controller.seed_lock(&intended.operation_id).unwrap();
                                    assert!(matches!(
                                        lock.try_lock(),
                                        Err(std::sync::TryLockError::WouldBlock)
                                    ));
                                    let found =
                                        arm::record_writer_origin(&intended, body, &live, DOMAIN)?;
                                    let inventory = arm::record_successor_inventory(
                                        &intended,
                                        body,
                                        &found,
                                        vec![successor_revision(&live)],
                                    )?;
                                    let replica = arm::record_successor_replica(
                                        id,
                                        body,
                                        &inventory,
                                        "writer-local",
                                        false,
                                    )?;
                                    Some((found, inventory, replica))
                                }),
                            }
                        }),
                    })
                    .is_ok()
            );
            let mut rest = fixture_with(false, Some(TOKEN));
            rest.app = crate::server::configured_routes(
                rest.service.clone().with_tenant_deployments(d.clone()),
            );
            let admin = d.locked_admin.as_ref().unwrap().0.clone();
            let rt = tokio::runtime::Builder::new_current_thread()
                .on_thread_start(move || model_overlay(&admin))
                .enable_all()
                .build()
                .unwrap();
            let path = format!("/v1/admin/tenant-deployment-operations/{op}/ready");
            for field in ["capacity_review", "compute_review"] {
                let sizing = format!("/v1/admin/tenant-deployment-operations/{op}?{field}=true");
                let (status, refused) = rt.block_on(rest.call("GET", &sizing, None));
                assert_eq!(status, StatusCode::CONFLICT, "no sizing after writer claim");
                assert!(refused.get(field).is_none());
            }
            let body =
                json!({"writer_app":plan["app_resource_id"], "validator":input["validator"]});
            assert_eq!(
                rt.block_on(rest.call_as(None, "POST", &path, Some(body.clone())))
                    .0,
                StatusCode::UNAUTHORIZED
            );
            let post = |path: &str, body: Value| rt.block_on(rest.call("POST", path, Some(body)));
            assert_eq!(
                post(&path.replace(op, &"a".repeat(32)), body.clone()).1["error"]["code"],
                "ready_successor_unbound"
            );
            for (field, value, code) in [
                (
                    "validator",
                    json!("aaaaaaaaaaaa"),
                    "ready_successor_unbound",
                ),
                (
                    "writer_app",
                    json!(format!("{}-wrong", body["writer_app"].as_str().unwrap())),
                    "writer_unbound",
                ),
            ] {
                let mut wrong = body.clone();
                wrong[field] = value;
                assert_eq!(post(&path, wrong).1["error"]["code"], code);
            }
            let mut injected = body.clone();
            injected["step"] = json!({"kind":"publish_pending"});
            assert!(post(&path, injected).0.is_client_error());
            assert_eq!(reads.load(Ordering::SeqCst), 1);
            let (status, report) = post(&path, body);
            assert_eq!(status, StatusCode::OK, "{}", report["error"]["code"]);
            assert_eq!(report["operation_id"], *op);
            assert_eq!(report["stage"], "writer_observed");
            assert_eq!(report["proof"]["validation"], "authenticated");
            assert_eq!(report["proof"]["freshness"], "causal");
            assert_eq!(report["proof"]["epoch"], 2);
            assert_eq!(report["activation"]["state"], "refused");
            assert_eq!(report["activation"]["code"], "serving_freshness_unproven");
            assert_eq!(report["witness_revision"], witness["witness_revision"]);
            assert_eq!(report["activated"], false);
            assert_eq!(
                report["proof"],
                result.as_ref().unwrap()["bootstrap"]["proof"]
            );
            if !d.dedicated_aca_profiles.is_empty() {
                dedicated::verify_reader(
                    d,
                    &rest,
                    &rt,
                    intent,
                    pending_watch.take().unwrap(),
                    || {
                        pending_step("renew_pending").unwrap();
                    },
                );
                assert_eq!(reads.load(Ordering::SeqCst), 3);
                drop(site);
                trust.stop();
                return None;
            }
        } else if case == Case::Activate {
            sent = Some(activate.take().unwrap()(
                capture.take().unwrap(),
                approved.take().unwrap(),
            ));
        }
        drop(site);
        trust.stop();
        assert_eq!(
            store.get(&object, 65_536).unwrap().etag != version,
            matches!(case, Case::Renewed | Case::Withdrawn),
            "{case:?}"
        );
        let signed = matches!(
            case,
            Case::Valid
                | Case::Activate
                | Case::Moved(3)
                | Case::Restarted(3)
                | Case::Paused(3)
                | Case::Denied
                | Case::Listing
                | Case::Withdrawn
        );
        assert_eq!(
            reads.load(Ordering::SeqCst),
            usize::from(signed) + usize::from(case == Case::Valid),
            "{case:?}"
        );
        if matches!(case, Case::Denied | Case::Listing) {
            assert_eq!(result.unwrap_err().code, "validator_unauthenticated");
        } else if matches!(case, Case::Paused(_)) {
            assert_eq!(result.unwrap_err().code, "projection_stale");
        } else if !matches!(case, Case::Valid | Case::Activate) {
            assert_eq!(result.unwrap_err().code, "readiness_unproven", "{case:?}");
        } else {
            let observed = &result.unwrap()["bootstrap"];
            assert_eq!(observed["stage"], "writer_observed");
            assert_eq!(observed["activated"], false);
            assert_eq!(observed["deployable"], false);
            assert_eq!(observed["witness_revision"], witness["witness_revision"]);
            assert_eq!(observed["generation"], witness["generation"]);
            assert_eq!(origins.get(), 3);
        }
        if case == Case::Valid {
            // Approval uses the installed loopback. Take activation evidence
            // only after approval, against the next fresh Pending revision.
            approved = Some(approve.take().unwrap()());
        }
    }
    let withdrawn = store.get(&object, 65_536).unwrap().etag;
    let request = ReadyRequest {
        writer_app: plan["app_resource_id"].as_str().unwrap().to_owned(),
        validator: input["validator"].as_str().unwrap().to_owned(),
    };
    assert!(bootstrap_writer::ready(d, op, &request).is_err());
    assert_eq!(
        pending_step("renew_pending").unwrap_err().code,
        "projection_pending_changed"
    );
    assert_eq!(store.get(&object, 65_536).unwrap().etag, withdrawn);
    sent
}

fn capacity_trial(measure: &Value, measured: &Value) -> Value {
    let capacity = &measured["requirements"];
    let restore = &capacity["restore"];
    let mut trial = measure.clone();
    trial["step"]["kind"] = json!("measure_capacity");
    trial["step"]["approval_sha256"] = capacity["approval_sha256"].clone();
    trial["step"]["binary_sha256"] = measured["exercise"]["platform"]["binary_sha256"].clone();
    let envelope = crate::server::writer_authority::ClaimedAttempt::trial_envelope(
        restore["restored_bytes"].as_u64().unwrap(),
        restore["segment_bytes"].as_u64().unwrap(),
        capacity["first_write"]["growth_bytes"].as_u64().unwrap(),
    );
    let proposed = json!({
        "schema":"vlite.s8-capacity-record/1",
        "measurement_profile_id":crate::server::writer_authority::image::capacity::PENDING_PROFILE,
        "budget_bytes":128u64 << 20,
        "overhead_bytes":2u64 << 20,
        "free_reserve_bytes":8u64 << 20,
        "largest_spool_bytes":envelope.max_database_bytes,
        "restore_envelope":envelope
    })
    .to_string();
    trial["step"]["record_sha256"] = json!(sha256_hex(proposed.as_bytes()));
    trial["step"]["record"] = json!(proposed);
    trial
}

fn regenerate_capacity(candidate: &Value, report: &Value) -> Vec<u8> {
    let evidence = &report["exercise"]["capacity_trial"];
    let line = evidence["measurement_line"].as_str().unwrap().as_bytes();
    assert_eq!(evidence["measurement_sha256"], sha256_hex(line));
    assert_eq!(
        evidence["record_sha256"],
        candidate["step"]["record_sha256"]
    );
    let bytes = crate::server::writer_authority::image::capacity::generator::generate(
        candidate["step"]["record"].as_str().unwrap().as_bytes(),
        line,
    )
    .unwrap();
    assert_eq!(evidence["capacity_file_sha256"], sha256_hex(&bytes));
    bytes
}

fn deployment_request(candidate: &Value, report: &Value) -> Value {
    let mut request = candidate.clone();
    request["step"] = json!({
        "kind":"approve_deployment",
        "acknowledgement":candidate["step"]["acknowledgement"],
        "record":candidate["step"]["record"],
        "measurement_line":report["exercise"]["capacity_trial"]["measurement_line"],
        "approval":report["deployment_draft"],
    });
    request
}

fn delivery_request(decision: &Value, review: &Value) -> Value {
    let mut request = decision.clone();
    let step = request["step"].as_object_mut().unwrap();
    step.remove("approval");
    step.insert("kind".into(), json!("deliver_writer"));
    step.insert(
        "deployment_approval_sha256".into(),
        review["bootstrap"]["deployment_approval_sha256"].clone(),
    );
    request
}

struct Meter<'a> {
    environment: String,
    current: Box<dyn Fn() -> f64 + 'a>,
}

fn cores_usage(current: f64) -> Value {
    json!({"value":[{"name":{"value":"ManagedEnvironmentConsumptionCores"},
        "currentValue":current,"limit":5}]})
}

impl aca::preflight_evidence::Usages for Meter<'_> {
    fn environment_usages(&self, environment: &str) -> Result<Value, String> {
        assert_eq!(environment, self.environment);
        Ok(cores_usage((self.current)()))
    }
}

fn compute_record(plan: &Value) -> Value {
    let environment = plan["body"]["properties"]["managedEnvironmentId"]
        .as_str()
        .unwrap();
    let image = &plan["body"]["properties"]["template"]["containers"][0]["image"];
    json!({
        "schema":"vlite.tenant-preflight/1", "environment":environment,
        "qualification":{"images":[image],"evidence_sha256":"a".repeat(64),
            "qualified_by":"test","expires_unix_ms":now()+DAY},
        "quota":{"apps_per_environment":1},
        "budget":{"approved_by":"test","subscription":environment.split('/').nth(2).unwrap(),
            "max_apps":1,"max_cores_milli":1000,"max_memory_mib":2048}
    })
}

fn check_writer_preflight(
    d: &Deployments,
    intent: &Intent,
    plan: &Value,
    deliver: &Value,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    memory: &Arc<Memory>,
) {
    use aca::preflight_evidence::{RECORD, Source};
    use seed::custody::first_writer::Platform;

    let op = &intent.operation_id;
    let path = d.locked_admin.as_ref().unwrap().0.join(RECORD);
    let record = compute_record(plan);
    let run = |value: &Value, current, on_read: Box<dyn Fn()>| {
        let source = Source::for_test(
            path.clone(),
            Box::new(Meter {
                environment: record["environment"].as_str().unwrap().into(),
                current: Box::new(move || {
                    on_read();
                    current
                }),
            }),
        );
        bootstrap_writer::execute_over(
            d,
            None,
            op,
            value.to_string().as_bytes(),
            &connect,
            Some(Platform::Preflight(&source)),
            || panic!("unexpected readiness probe"),
        )
    };
    let mut request = deliver.clone();
    request["step"]["kind"] = json!("preflight_writer");
    let no_read = || {
        run(&request, 0.0, Box::new(|| panic!("unexpected quota read")))
            .unwrap_err()
            .code
    };
    assert_eq!(no_read(), "qualification_missing");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, record.to_string()).unwrap();
    let checked = run(&request, 4.0, Box::new(|| {})).unwrap();
    let result = &checked["bootstrap"];
    assert_eq!(result["stage"], "writer_preflight_checked");
    assert_eq!(
        result["peak"],
        json!({"apps":1,"cores_milli":1000,"memory_mib":2048})
    );
    assert_eq!(
        result["deployment_approval_sha256"],
        deliver["step"]["deployment_approval_sha256"]
    );
    assert_eq!(result["qualified"], false);
    assert_eq!(result["deployable"], false);
    assert_eq!(
        run(&request, 4.25, Box::new(|| {})).unwrap_err().code,
        "quota_exceeded"
    );
    let mut changed = request.clone();
    changed["step"]["deployment_approval_sha256"] = json!("b".repeat(64));
    assert_eq!(
        run(&changed, 0.0, Box::new(|| panic!())).unwrap_err().code,
        "successor_deployment_mismatch"
    );
    changed = request.clone();
    changed["step"]["qualified"] = json!(true);
    assert_eq!(
        run(&changed, 0.0, Box::new(|| panic!())).unwrap_err().code,
        "operation_request_invalid"
    );
    assert_eq!(
        run(deliver, 0.0, Box::new(|| panic!())).unwrap_err().code,
        "encrypted_capacity_unqualified"
    );

    let other = path.clone();
    let revoked = run(
        &request,
        0.0,
        Box::new(move || fs::remove_file(&other).unwrap()),
    );
    assert_eq!(revoked.unwrap_err().code, "qualification_missing");
    fs::write(&path, record.to_string()).unwrap();
    let review = d.ops.name(op, "successor-deployment-approval.json");
    let store = memory.clone();
    let saved = store.raw(&review).unwrap();
    let replaced = run(
        &request,
        0.0,
        Box::new(move || store.set_raw(&review, &saved)),
    );
    assert_eq!(replaced.unwrap_err().code, "successor_deployment_mismatch");
    let dispatch = d.ops.name(op, "successor-delivery.json");
    assert!(memory.raw(&dispatch).is_none());
    memory.set_raw(&dispatch, b"{}");
    assert_eq!(no_read(), "successor_deployment_mismatch");
    memory.remove(&dispatch);
    fs::remove_file(path).unwrap();
}

#[test]
fn encrypted_rest_create_hands_off_its_own_seed_without_releasing_the_slot() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let admin = open(&rest.memory, dir.path());
    let (intent, input) = issue(&mut rest, admin, "contoso");
    let op = &intent.operation_id;
    let d = with_publication(open(&rest.memory, dir.path()), op, &input);
    let tenant = &intent.tenant_id;
    let fence = seed_fence(&d.ops, op).unwrap();
    let handoff = seed::published(&d.ops, d.handoff().unwrap(), op).unwrap();
    let key = dir.path().join(format!("tenant-seed-{op}.key"));
    let original = fs::read(&key).unwrap();
    let generation = rest.snapshot().lifecycle(tenant).unwrap().generation;
    let validator = input["validator"].as_str().unwrap();
    let policy = Admitted {
        revision: None,
        policy: serde_json::from_value(input["policy"].clone()).unwrap(),
    };
    let request = Request {
        intent: &intent,
        generation,
        validator,
        policy: &policy,
        local_publication: None,
        local_pending: None,
        local_capacity: None,
    };
    let meta = Arc::new(Memory::default());
    let data = Arc::new(Memory::default());
    let connect = |target: &Target| {
        assert_eq!(target, &policy.policy.target);
        Ok(Sets::new(
            meta.clone(),
            data.clone(),
            false,
            target.prefix.clone(),
        ))
    };
    let run = |ack| request.run_over(&d, ack, connect);
    let execute = |value: &Value| {
        bootstrap_writer::execute(&d, None, op, value.to_string().as_bytes(), connect)
    };
    let schedule = || {
        d.publish_candidate(op, |d, op, approval, _| {
            approval.publish(d, None, op, connect)
        })
    };
    let review = || {
        request.execute(
            &d,
            &seed::custody::first_writer::BootstrapStep::ReviewPaired,
            None,
            connect,
            || panic!("review cannot probe"),
            None,
        )
    };
    assert!(review().is_err(), "a GET cannot publish a fresh seed");
    assert_eq!(
        bootstrap_writer::publication_review(&d, &intent, "another-admin", StatusReview::Seed)
            .unwrap_err()
            .code,
        "seed_review_unbound"
    );
    let delivery = d.ops.name(op, "delivery.json");
    let acknowledged = rest.memory.raw(&delivery).unwrap();
    rest.memory.remove(&delivery);
    assert!(
        !d.publish_candidate(op, |_, _, _, _| panic!("no acknowledgement"))
            .unwrap()
    );
    rest.memory.set_raw(&delivery, &acknowledged);
    let trust = d.ops.name(op, "reader-trust.json");
    let pin = rest.memory.raw(&trust).unwrap();
    rest.memory.remove(&trust);
    assert!(schedule().is_err());
    assert!(
        rest.memory.raw(&trust).is_none(),
        "never provision missing trust"
    );
    rest.memory.set_raw(&trust, b"{}");
    assert_eq!(schedule().unwrap_err().code, "reader_trust_mismatch");
    rest.memory.set_raw(&trust, &pin);
    let refused = publication(&input).publish(&d, None, op, |target| {
        rest.memory.remove(&trust);
        connect(target)
    });
    assert!(
        refused.is_err(),
        "trust withdrawn before irreversible selection"
    );
    assert!(rest.memory.raw(&trust).is_none());
    rest.memory.set_raw(&trust, &pin);
    for (field, value) in [
        ("expected_lifecycle_generation", json!(generation + 1)),
        ("validator", json!("aaaaaaaaaaaa")),
        ("request_digest", json!("0".repeat(64))),
        ("policy", {
            let mut policy = input["policy"].clone();
            policy["target"]["prefix"] = json!("tenants/other/");
            policy
        }),
    ] {
        let mut stale = input.clone();
        stale[field] = value;
        assert!(
            publication(&stale)
                .publish(&d, None, op, |_| panic!("stale {field}"))
                .is_err()
        );
    }
    let mut other = Admitted {
        policy: policy.policy.clone(),
        revision: policy.revision,
    };
    other.policy.target.client_id = None;
    assert!(
        Request {
            policy: &other,
            ..request
        }
        .run_over(&d, None, connect)
        .is_err()
    );
    assert!(
        Request {
            generation: generation + 1,
            ..request
        }
        .run_over(&d, None, connect)
        .is_err()
    );
    assert!(meta.names().is_empty() && data.names().is_empty());
    assert_eq!(d.ops.journal(op).unwrap().steps.len(), 1);
    let stale_origin = format!("{}seed-origins/v1/stale", policy.policy.target.prefix);
    meta.set_raw(&stale_origin, b"prior approval");
    assert!(execute(&input).is_err());
    assert_eq!(
        d.ops.journal(op).unwrap().steps.len(),
        1,
        "refuse a used prefix before irreversible selection"
    );
    assert!(d.ops.binding(op).unwrap().is_none());
    meta.remove(&stale_origin);
    let sets = connect(&policy.policy.target).unwrap();
    let record = || sets.read_authority().unwrap().unwrap();
    rest.memory.fault(
        Op::Put,
        &d.ops.name(op, "journal.json"),
        Fault::Refuse,
        1,
        1,
    );
    assert!(schedule().is_err());
    let published = record();
    assert!(
        review().is_err(),
        "a GET cannot settle an interrupted publication"
    );
    assert_eq!(published.record.epoch, 1);
    assert_eq!(
        rest.snapshot().writer_profile(tenant),
        Some(WriterProfile::DisposableV1)
    );
    assert_eq!(
        d.ops.journal(op).unwrap().steps[1].outcome,
        StepOutcome::Uncertain {}
    );
    let binding = d.ops.name(op, "binding.json");
    let held = rest.memory.raw(&binding).unwrap();
    rest.memory.remove(&binding);
    assert!(
        schedule().is_err(),
        "publication already implies a bound target"
    );
    assert!(rest.memory.raw(&binding).is_none());
    rest.memory.set_raw(&binding, &held);
    let mut changed = input.clone();
    changed["policy"]["disposable_writer"]["max_unarchived_commits"] = json!(9);
    assert!(
        publication(&changed)
            .publish(&d, None, op, connect)
            .is_err()
    );
    assert_eq!(
        d.ops.journal(op).unwrap().steps[1].outcome,
        StepOutcome::Uncertain {}
    );
    let archived = data.names();
    assert!(schedule().unwrap());
    assert!(matches!(
        d.ops.journal(op).unwrap().steps[1].outcome,
        StepOutcome::Settled { .. }
    ));
    assert_eq!(record(), published);
    assert_eq!(data.names(), archived);
    assert_eq!(fs::read(&key).unwrap(), original);
    let Outcome::Published(report) = run(None).unwrap() else {
        panic!()
    };
    assert_eq!(report.loss, Loss::Unknown);
    assert_eq!(report.epoch, 1);
    assert_eq!(
        report.archived.as_ref().unwrap().chain_sha256,
        handoff.receipt.database_digest
    );
    let first = record();
    assert_eq!(first, published);
    let result = execute(&input).unwrap();
    assert_eq!(result["bootstrap"]["report"], json!(report));
    assert_eq!(
        result["bootstrap"]["acknowledgement"]["expected_epoch"],
        "1"
    );
    assert!(
        status(&d, op).unwrap()["next_step"]
            .as_str()
            .unwrap()
            .contains("loss report")
    );
    let journal = d.ops.journal(op).unwrap();
    assert_eq!(run(None).unwrap(), Outcome::Published(report.clone()));
    let versions = || {
        [&rest.memory, &meta, &data].map(|store| {
            store
                .names()
                .into_iter()
                .map(|name| {
                    let blob = store.get(&name, u64::MAX).unwrap();
                    (name, blob.etag)
                })
                .collect::<Vec<_>>()
        })
    };
    let before = versions();
    let Outcome::Plan(inspected) = review().unwrap() else {
        panic!()
    };
    assert_eq!(inspected["report"], json!(report.decimal_view()));
    assert_eq!(
        inspected["acknowledgement"],
        result["bootstrap"]["acknowledgement"]
    );
    assert_eq!(
        versions(),
        before,
        "no control, coordination or archive writes"
    );
    assert_eq!(fs::read(&key).unwrap(), original);
    let journal_name = d.ops.name(op, "journal.json");
    let stored = rest.memory.raw(&journal_name).unwrap();
    let mut wrong = journal.clone();
    wrong.steps[1].outcome = StepOutcome::Settled {
        observed: "f".repeat(64),
    };
    rest.memory
        .set_raw(&journal_name, &serde_json::to_vec(&wrong).unwrap());
    assert!(
        review().is_err(),
        "a shaped but false witness is not evidence"
    );
    assert_eq!(d.ops.journal(op).unwrap(), wrong);
    rest.memory.set_raw(&journal_name, &stored);
    let control = rest.memory.clone();
    let withdrawn = trust.clone();
    data.hook(Op::Get, "", move || control.remove(&withdrawn));
    assert!(review().is_err(), "trust must survive archive inspection");
    assert!(rest.memory.raw(&trust).is_none());
    rest.memory.set_raw(&trust, &pin);
    let publication = dir
        .path()
        .join("tenant-seeds")
        .join(format!("{op}.seed-publish-receipt.json"));
    let saved = publication.with_extension("saved");
    fs::rename(&publication, &saved).unwrap();
    assert!(review().is_err());
    assert!(
        run(None).is_err(),
        "a settled step cannot recreate a lost receipt"
    );
    assert!(!publication.exists());
    fs::rename(&saved, &publication).unwrap();
    let changed = Admitted {
        policy: policy.policy.clone(),
        revision: Some(7),
    };
    assert!(
        Request {
            policy: &changed,
            ..request
        }
        .run_over(&d, None, connect)
        .is_err()
    );
    assert!(
        Request {
            validator: "different",
            ..request
        }
        .run_over(&d, None, connect)
        .is_err()
    );
    assert_eq!(record(), first);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    let ack = TransferAcknowledgement {
        report_id: report.report_id.clone(),
        expected_epoch: report.epoch.into(),
        expected_revision: report.revision.clone(),
    };
    assert_eq!(result["bootstrap"]["acknowledgement"], json!(ack));
    let mut launch = input.clone();
    launch["step"] = json!({"kind":"writer_plan","acknowledgement":ack});
    assert!(execute(&launch).is_err(), "planning must not transfer");
    let mut sizing = launch.clone();
    sizing["step"]["kind"] = json!("capacity_requirements");
    assert!(execute(&sizing).is_err(), "sizing must not transfer");
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    let object = format!(
        "{}sets/{}/objects/{}",
        policy.policy.target.prefix,
        report.archived.as_ref().unwrap().set_id,
        handoff.receipt.database_digest
    );
    let bytes = data.raw(&object).unwrap();
    data.remove(&object);
    assert!(
        review().is_err(),
        "review must not replace a missing object"
    );
    assert!(run(None).is_err() && run(Some(&ack)).is_err());
    assert!(data.raw(&object).is_none());
    let mut damaged = bytes.clone();
    damaged[0] ^= 1;
    data.set_raw(&object, &damaged);
    assert!(review().is_err(), "matching length does not prove the seed");
    assert_eq!(data.raw(&object).unwrap(), damaged);
    data.set_raw(&object, &bytes);
    let mut stale = ack.clone();
    stale.report_id = sha256_hex(b"stale");
    assert!(run(Some(&stale)).is_err());
    assert_eq!(record(), first);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    let backup = key.with_extension("held");
    fs::rename(&key, &backup).unwrap();
    assert!(review().is_err());
    assert_eq!(
        run(Some(&ack)).unwrap_err().code,
        "seed_key_custody_unproven"
    );
    assert!(!key.exists());
    fs::rename(&backup, &key).unwrap();
    let storage = d.ops.name(op, "writer-storage.json");
    let held = rest.memory.raw(&storage).unwrap();
    rest.memory.remove(&storage);
    assert!(review().is_err());
    assert!(run(Some(&ack)).is_err());
    assert!(rest.memory.raw(&storage).is_none());
    rest.memory.set_raw(&storage, &held);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    // The lifecycle driver holds the guard before accepting phase two.
    // The first attempt can die with neither; the second with only the hold.
    meta.fault(Op::Put, guard::OBJECT, Fault::Refuse, 0, 1);
    assert!(run(Some(&ack)).is_err());
    assert!(
        Guards::new(meta.clone(), &policy.policy.target.prefix)
            .current()
            .unwrap()
            .is_none()
    );
    assert_eq!(record(), first);
    rest.memory
        .fault(Op::Put, "failover-operations/", Fault::Refuse, 0, 1);
    assert!(run(Some(&ack)).is_err());
    assert_eq!(
        Guards::new(meta.clone(), &policy.policy.target.prefix)
            .current()
            .unwrap()
            .unwrap()
            .state,
        guard::State::Held
    );
    assert_eq!(record().record, first.record);
    assert!(run(Some(&stale)).is_err());
    // Once its report is recorded (ReportReady, Acknowledged or
    // TransferPending) a retry continues the transfer under that same
    // observation: taking ownership again must not barrier the authority
    // version prepare and dispatch are conditioned on, or they would stay
    // stale forever.
    let stands = || {
        let names = rest.memory.names();
        let name = names
            .iter()
            .find(|name| name.contains("failover-operations/"))
            .unwrap();
        let record: Value = serde_json::from_slice(&rest.memory.raw(name).unwrap()).unwrap();
        record["status"]["phase"].as_str().unwrap().to_owned()
    };
    let mut reported = None;
    for phase in ["report_ready", "acknowledged", "transfer_pending"] {
        let control = rest.memory.clone();
        transfer_verbs::on_phase_two_write(&rest.memory, phase, move |_| {
            control.fault(Op::Put, "failover-operations/", Fault::Refuse, 0, 1);
        });
        let refused = run(Some(&ack)).unwrap_err();
        assert_ne!(
            refused.code, "transfer_acknowledgement_mismatch",
            "the retry reaching {phase} found its own report stale"
        );
        assert_eq!(stands(), phase);
        let observed = record();
        assert_eq!(observed.record, first.record);
        assert_eq!(
            *reported.get_or_insert_with(|| observed.clone()),
            observed,
            "the retry reaching {phase} moved the version its report observed"
        );
        assert!(run(Some(&stale)).is_err());
        assert_eq!(stands(), phase);
    }
    let control = rest.memory.clone();
    transfer_verbs::on_phase_two_write(&rest.memory, "reconciling", move |_| {
        control.fault(Op::Put, "failover-operations/", Fault::Refuse, 0, 1);
    });
    assert!(run(Some(&ack)).is_err());
    let dispatched = record();
    assert_eq!(dispatched.record.epoch, 2);
    assert_eq!(
        d.ops.journal(op).unwrap().steps[2].outcome,
        StepOutcome::Uncertain {}
    );
    assert!(run(Some(&stale)).is_err());
    assert_eq!(record(), dispatched);
    // Lose the Create journal settlement after the phase-two seal. A
    // retry must observe that same transfer, not advance another epoch.
    rest.memory.fault(
        Op::Put,
        &d.ops.name(op, "journal.json"),
        Fault::Refuse,
        0,
        1,
    );
    assert!(run(Some(&ack)).is_err());
    let landed = record();
    assert_eq!(landed.record.epoch, 2);
    assert_eq!(landed.record, dispatched.record);
    assert_eq!(
        d.ops.journal(op).unwrap().steps[2].outcome,
        StepOutcome::Uncertain {}
    );
    assert!(run(Some(&stale)).is_err());
    assert!(execute(&launch).is_err(), "missing Create settlement");
    assert!(execute(&sizing).is_err(), "missing Create settlement");
    let Outcome::Transferred(done) = run(Some(&ack)).unwrap() else {
        panic!()
    };
    assert_eq!(done.epoch, 2);
    assert_eq!(done.fence, fence);
    let second = record();
    assert_eq!(second, landed);
    assert_eq!(second.record.base, first.record.head);
    assert_eq!(second.record.epoch, 2);
    assert!(review().is_err(), "a transferred seed is not reviewable");
    assert!(
        schedule().is_err(),
        "a publication grant cannot follow transfer"
    );
    assert_eq!(record(), second);
    assert!(second.record.writer_id.is_none() && second.record.head.is_none());
    let state = rest.snapshot();
    assert_eq!(
        state.writer_profile(tenant),
        Some(WriterProfile::DisposableV1)
    );
    assert_eq!(state.lifecycle(tenant).unwrap().generation, generation);
    assert!(matches!(
        holds(&state, &intent),
        Some(Slot::Reserved {
            kind: Kind::Create,
            receipt: None,
            ..
        })
    ));
    assert!(state.record_for(tenant).is_none());
    let guard = Guards::new(meta.clone(), &policy.policy.target.prefix)
        .current()
        .unwrap()
        .unwrap();
    assert_eq!(guard.operation_id, *op);
    assert_eq!(guard.state, guard::State::WriteEnabled);
    let settled = d.ops.journal(op).unwrap();
    let mut command = input.clone();
    command["step"] = json!({"kind":"transfer","acknowledgement":ack});
    let result = execute(&command).unwrap();
    assert_eq!(result["bootstrap"]["receipt"], done.receipt);
    assert_eq!(result["bootstrap"]["phase_two_id"], done.phase_two_id);
    let planned = execute(&launch).unwrap();
    assert_eq!(planned, execute(&launch).unwrap());
    let writer = &planned["bootstrap"];
    assert_eq!(writer["stage"], "writer_plan");
    assert_eq!(writer["receipt"], done.receipt);
    assert_eq!(writer["authority_revision"], second.record.revision);
    assert_eq!(
        writer["plan"]["app_resource_id"],
        d.ops.binding(op).unwrap().unwrap().target.app_resource_id
    );
    assert_eq!(writer["plan"]["deployable"], false);
    check_successor_origin(&intent, &writer["plan"]);
    assert_eq!(
        writer["plan"]["projection_sha256"]["archive-policy.json"],
        policy.capture().unwrap().sha256
    );
    let mut changed = launch.clone();
    changed["step"]["acknowledgement"] = json!(stale);
    assert!(execute(&changed).is_err());
    changed = launch.clone();
    changed["step"]["capacity"] = json!({"qualified":true});
    assert!(execute(&changed).is_err());
    let approval_name = d.ops.name(op, "successor-approval.json");
    let draft = &writer["approval_draft"];
    assert_eq!(draft["app_resource_id"], writer["plan"]["app_resource_id"]);
    assert_eq!(draft["config_digest"], writer["plan"]["config_digest"]);
    assert_eq!(draft["receipt"], done.receipt);
    let mut approve = launch.clone();
    approve["step"]["kind"] = json!("approve_writer");
    approve["step"]["approval"] = draft.clone();
    for field in [
        "app_resource_id",
        "config_digest",
        "receipt",
        "binding_sha256",
    ] {
        let mut wrong = approve.clone();
        wrong["step"]["approval"][field] = json!("a".repeat(64));
        assert_eq!(
            execute(&wrong).unwrap_err().code,
            "successor_approval_mismatch"
        );
    }
    let mut wrong = approve.clone();
    wrong["step"]["approval"]["deployable"] = json!(true);
    assert!(execute(&wrong).is_err());
    assert!(rest.memory.raw(&approval_name).is_none());
    // Sizing needs the recorded approval; it never records one itself.
    assert_eq!(
        execute(&sizing).unwrap_err().code,
        "successor_approval_missing"
    );
    assert!(rest.memory.raw(&approval_name).is_none());
    // Independent controller-initialization scenarios, all starting from
    // this same sealed transfer before the manual approval below.
    {
        use seed::custody::first_writer::BootstrapStep;
        let mut automatic = approve.clone();
        automatic["step"]["controller_pending"] = json!(true);
        execute(&automatic).unwrap();
        assert_eq!(
            execute(&approve).unwrap_err().code,
            "successor_approval_conflict"
        );
        let approved = rest.memory.raw(&approval_name).unwrap();
        let digest = sha256_hex(&approved);
        let spent = d.ops.name(op, "successor-pending-initialization.json");
        let control = Arc::new(Memory::default());
        let local = |target: &Target| {
            if *target == policy.policy.target {
                return connect(target);
            }
            Ok(Sets::new(
                control.clone(),
                control.clone(),
                false,
                target.prefix.clone(),
            ))
        };
        let initialize = |sha: &str| {
            request.execute(
                &d,
                &BootstrapStep::InitializePending {
                    acknowledgement: ack.clone(),
                    approval_sha256: sha.into(),
                },
                None,
                local,
                || panic!("initialization must not probe"),
                None,
            )
        };
        let mut manual = launch.clone();
        manual["step"]["kind"] = json!("publish_pending");
        assert_eq!(
            execute(&manual).unwrap_err().code,
            "successor_approval_mismatch"
        );
        manual["step"]["kind"] = json!("initialize_pending");
        manual["step"]["approval_sha256"] = json!(digest);
        assert_eq!(
            execute(&manual).unwrap_err().code,
            "operation_request_invalid"
        );
        assert_eq!(
            initialize(&"0".repeat(64)).unwrap_err().code,
            "successor_approval_mismatch"
        );
        rest.memory.fault(Op::Put, &spent, Fault::Before, 0, 1);
        assert!(initialize(&digest).is_err());
        assert!(control.names().is_empty());
        assert!(rest.memory.raw(&spent).is_none());
        rest.memory.fault(Op::Put, &spent, Fault::After, 0, 1);
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "pending_initialization_spent"
        );
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "pending_initialization_spent"
        );
        assert!(control.names().is_empty());
        rest.memory.remove(&spent);
        let (store, name, same) = (rest.memory.clone(), approval_name.clone(), approved.clone());
        rest.memory
            .hook(Op::Put, &spent, move || store.set_raw(&name, &same));
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "successor_approval_mismatch"
        );
        assert!(control.names().is_empty());
        assert!(rest.memory.raw(&spent).is_some());
        rest.memory.remove(&spent);
        control.fault(Op::Put, "projection.json", Fault::Before, 0, 1);
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "projection_indeterminate"
        );
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "pending_initialization_spent"
        );
        assert!(control.names().is_empty());
        rest.memory.remove(&spent);
        control.fault(Op::Put, "projection.json", Fault::After, 0, 1);
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "projection_indeterminate"
        );
        let [name]: [String; 1] = control.names().try_into().unwrap();
        let original = control.get(&name, 65_536).unwrap();
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "pending_initialization_spent"
        );
        assert_eq!(control.get(&name, 65_536).unwrap().etag, original.etag);
        control.remove(&name);
        assert_eq!(
            initialize(&digest).unwrap_err().code,
            "pending_initialization_spent"
        );
        assert!(control.names().is_empty());
        assert_eq!(record(), second);
        assert_eq!(d.ops.journal(op).unwrap(), settled);
        rest.memory.remove(&spent);
        rest.memory.remove(&approval_name);
    }
    rest.memory
        .fault(Op::Put, &approval_name, Fault::Before, 0, 1);
    assert!(execute(&approve).is_err());
    assert!(rest.memory.raw(&approval_name).is_none());
    rest.memory
        .fault(Op::Put, &approval_name, Fault::After, 0, 1);
    let approved = execute(&approve).unwrap();
    assert_eq!(
        approved["bootstrap"]["stage"],
        "writer_configuration_approved"
    );
    assert_eq!(approved["bootstrap"]["deployable"], false);
    let saved = rest.memory.raw(&approval_name).unwrap();
    assert_eq!(
        request
            .execute(
                &d,
                &seed::custody::first_writer::BootstrapStep::InitializePending {
                    acknowledgement: ack.clone(),
                    approval_sha256: sha256_hex(&saved),
                },
                None,
                connect,
                || panic!("no probe"),
                None,
            )
            .unwrap_err()
            .code,
        "successor_approval_mismatch"
    );
    let stored: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(stored["operation_id"], *op);
    assert_eq!(stored["approval"], *draft);
    assert_eq!(execute(&approve).unwrap(), approved);
    assert_eq!(execute(&launch).unwrap(), planned);
    // Sizing the approved writer before any deployment: exact, repeatable
    // and read-only, from the transfer's authenticated restore metadata.
    let contents = |store: &Memory| {
        store
            .names()
            .into_iter()
            .map(|name| {
                let bytes = store.raw(&name);
                (name, bytes)
            })
            .collect::<Vec<_>>()
    };
    let stores = || (contents(&rest.memory), contents(&meta), contents(&data));
    let before = stores();
    let sized = execute(&sizing).unwrap();
    assert_eq!(execute(&sizing).unwrap(), sized);
    assert_eq!(stores(), before, "sizing must not write");
    assert_eq!(d.ops.journal(op).unwrap(), settled);
    assert_eq!(record(), second);
    let capacity = &sized["bootstrap"];
    assert_eq!(capacity["stage"], "capacity_requirements");
    assert_eq!(capacity["deployable"], false);
    assert_eq!(capacity["qualified"], false);
    assert_eq!(capacity["approval_sha256"], sha256_hex(&saved));
    for field in [
        "app_resource_id",
        "config_digest",
        "receipt",
        "binding_sha256",
    ] {
        assert_eq!(capacity[field], draft[field], "{field}");
    }
    assert_eq!(capacity["phase_two_id"], done.phase_two_id);
    assert_eq!(capacity["authority_revision"], second.record.revision);
    assert_eq!(
        capacity["archive_policy_sha256"],
        policy.capture().unwrap().sha256
    );
    assert_eq!(capacity["base"], json!(second.record.base));
    let main = &writer["plan"]["body"]["properties"]["template"]["containers"][0];
    assert_eq!(
        capacity["writer"],
        json!({
            "image": main["image"], "cpu": 0.5, "memory": "1Gi",
            "workload_profile": "Consumption", "volume": "data",
            "storage_type": "EmptyDir", "emptydir_allowance_bytes": 2u64 << 30,
        })
    );
    let loaded = d.ops.load(op).unwrap();
    let profile = aca::Profile::resolve(&loaded).unwrap();
    let seed_key = {
        use seed::SeedKeySource;
        d.custody()
            .unwrap()
            .original(&d.ops, &loaded, &profile, None)
            .unwrap()
            .resolve(profile.seed_key_version().unwrap())
            .unwrap()
            .unwrap()
            .key
    };
    let restore = sets
        .restore_plan_with_key(second.record.base.as_ref().unwrap(), Some(&seed_key))
        .unwrap();
    assert!(restore.database > 0 && restore.bundle > 0);
    assert_eq!(
        capacity["restore"],
        json!({
            "database_bytes": restore.database, "bundle_bytes": restore.bundle,
            "segment_bytes": restore.segments,
            "restored_bytes": restore.database + restore.segments,
            "margin_bytes": 64u64 << 20, "floor_bytes": restore.needed(),
        })
    );
    assert_eq!(capacity["headroom_bytes"], (2u64 << 30) - restore.needed());
    let first = &capacity["first_publication"];
    assert_eq!(
        first["floor_bytes"],
        restore.database + first["additional_bytes"].as_u64().unwrap()
    );
    let write = &capacity["first_write"];
    assert_eq!(write["growth_bytes"], 1u64 << 20);
    assert_eq!(write["retained_spool_bytes"], restore.database);
    assert_eq!(
        write["floor_bytes"],
        restore.database + write["additional_bytes"].as_u64().unwrap()
    );
    let claim = &capacity["before_claim"];
    let download = &capacity["before_download"];
    assert!(
        claim["additional_bytes"].as_u64().unwrap() > write["additional_bytes"].as_u64().unwrap()
    );
    assert!(
        claim["additional_inodes"].as_u64().unwrap() > first["additional_inodes"].as_u64().unwrap()
    );
    assert!(
        download["additional_bytes"].as_u64().unwrap()
            > claim["additional_bytes"].as_u64().unwrap() + restore.database
    );
    assert!(
        download["additional_inodes"].as_u64().unwrap()
            > claim["additional_inodes"].as_u64().unwrap() + 1
    );
    assert_eq!(
        capacity["writer_floor_bytes"].as_u64().unwrap(),
        [
            restore.needed(),
            first["floor_bytes"].as_u64().unwrap(),
            write["floor_bytes"].as_u64().unwrap()
        ]
        .into_iter()
        .max()
        .unwrap()
    );
    let scratch = tempfile::tempdir().unwrap();
    let required = restore.needed() + restore.database + restore.segments;
    let mut measure = sizing.clone();
    measure["step"]["kind"] = json!("measure_image");
    measure["step"]["work_dir"] = json!(scratch.path());
    measure["step"]["scratch_bytes"] = json!(required);
    let measured = execute(&measure).unwrap();
    let result = &measured["bootstrap"];
    assert_eq!(result["stage"], "image_measured");
    assert_eq!(&result["requirements"], capacity);
    assert_eq!(result["deployable"], false);
    assert_eq!(result["qualified"], false);
    let exercise = &result["exercise"];
    assert_eq!(exercise["required_scratch_bytes"], required);
    assert_eq!(
        exercise["authority_etag_sha256"],
        sha256_hex(second.etag.as_bytes())
    );
    assert_eq!(
        exercise["manifest_sha256"],
        capacity["base"]["manifest_sha256"]
    );
    assert_eq!(
        exercise["archived_policy_sha256"],
        capacity["archive_policy_sha256"]
    );
    assert_eq!(exercise["restored_bytes"], restore.database);
    assert_eq!(exercise["samples"][2]["files"], 3);
    assert!(exercise.get("capacity_trial").is_none());
    assert!(result.get("runtime_files").is_none());
    let candidate = capacity_trial(&measure, result);
    // The S8 generator maps only linux/amd64. Other native runners must
    // reject this trial without taking a pin or fetching a seed payload.
    if !cfg!(target_arch = "x86_64") {
        let (sent, downloaded) = std::sync::mpsc::channel();
        data.hook(Op::Get, "/objects/", move || sent.send(()).unwrap());
        let (sent, pinned) = std::sync::mpsc::channel();
        meta.hook(Op::Put, "reader-pins/", move || sent.send(()).unwrap());
        let failure = execute(&candidate).unwrap_err();
        assert_eq!(failure.code, "seed_successor_measurement_failed");
        assert!(failure.message.contains("writer_image_capacity_invalid"));
        assert!(downloaded.try_recv().is_err());
        assert!(pinned.try_recv().is_err());
        execute(&measure).unwrap();
        downloaded.try_recv().unwrap();
        pinned.try_recv().unwrap();
    } else {
        let proposed: Value =
            serde_json::from_str(candidate["step"]["record"].as_str().unwrap()).unwrap();
        let with_record = |record: &Value| {
            let mut request = candidate.clone();
            let text = record.to_string();
            request["step"]["record_sha256"] = json!(sha256_hex(text.as_bytes()));
            request["step"]["record"] = json!(text);
            request
        };
        let result = execute(&candidate).unwrap();
        let report = &result["bootstrap"];
        assert_eq!(report["stage"], "capacity_measured");
        assert_eq!(report["requirements"], *capacity);
        assert_eq!(report["qualified"], false);
        assert_eq!(report["deployable"], false);
        let trial_exercise = &report["exercise"];
        let evidence = &trial_exercise["capacity_trial"];
        let line = evidence["measurement_line"].as_str().unwrap();
        let manifest: Value = serde_json::from_str(line).unwrap();
        assert_eq!(manifest["platform"], trial_exercise["platform"]);
        for field in [
            "total_bytes",
            "total_inodes",
            "available_bytes",
            "available_inodes",
        ] {
            assert_eq!(manifest["volume"][field], trial_exercise[field]);
        }
        // Measurement precedes creation of the ledger directory and three
        // files. Either the restore reservation or startup can dominate.
        for restore_inodes in [1, 64] {
            let mut record = proposed.clone();
            record["restore_envelope"]["additional_peak_inodes"] = json!(restore_inodes);
            let record = record.to_string();
            let trial = crate::server::writer_authority::CapacityTrial {
                record: &record,
                record_sha256: &sha256_hex(record.as_bytes()),
                binary_sha256: manifest["platform"]["binary_sha256"].as_str().unwrap(),
                growth: write["growth_bytes"].as_u64().unwrap(),
                allowance: capacity["writer"]["emptydir_allowance_bytes"]
                    .as_u64()
                    .unwrap(),
            };
            let needed = 4 + restore_inodes.max(download["additional_inodes"].as_u64().unwrap());
            let mut limited = manifest.clone();
            limited["volume"]["available_inodes"] = json!(needed - 1);
            let error = trial
                .reproduce(restore, &limited.to_string())
                .err()
                .unwrap();
            assert!(error.contains("writer_image_space_insufficient"));
            limited["volume"]["available_inodes"] = json!(needed);
            trial.reproduce(restore, &limited.to_string()).unwrap();
        }
        let bytes = regenerate_capacity(&candidate, report);
        let decision = deployment_request(&candidate, report);
        let approval = &decision["step"]["approval"];
        assert_eq!(approval["app_resource_id"], draft["app_resource_id"]);
        assert_eq!(
            approval["configuration_sha256"],
            capacity["approval_sha256"]
        );
        assert_eq!(approval["record_sha256"], evidence["record_sha256"]);
        assert_eq!(
            approval["measurement_sha256"],
            evidence["measurement_sha256"]
        );
        assert_eq!(approval["capacity_file_sha256"], sha256_hex(&bytes));
        assert_eq!(
            approval["binary_sha256"],
            manifest["platform"]["binary_sha256"]
        );
        assert_eq!(approval["image"], capacity["writer"]["image"]);
        assert_eq!(
            approval["projection_sha256"],
            report["expected_writer_projection"]["projection_sha256"]
        );
        assert!(is_hex(approval["binding_sha256"].as_str().unwrap(), 64));
        for field in approval.as_object().unwrap().keys() {
            let mut wrong = decision.clone();
            wrong["step"]["approval"][field] = json!("0".repeat(64));
            assert_eq!(
                execute(&wrong).unwrap_err().code,
                "successor_deployment_mismatch",
                "{field}"
            );
        }
        for field in ["record", "measurement_line"] {
            let mut wrong = decision.clone();
            wrong["step"][field] = json!(format!("{} ", decision["step"][field].as_str().unwrap()));
            assert_eq!(
                execute(&wrong).unwrap_err().code,
                "successor_deployment_mismatch",
                "{field}"
            );
        }
        for field in ["qualified", "deployable", "body", "secrets", "actuator"] {
            let mut wrong = decision.clone();
            wrong["step"][field] = json!(true);
            assert_eq!(
                execute(&wrong).unwrap_err().code,
                "operation_request_invalid"
            );
        }
        assert_eq!(stores(), before);
        let mount = report["runtime_files"].as_array().unwrap();
        let references = writer["plan"]["body"]["properties"]["template"]["volumes"][2]["secrets"]
            .as_array()
            .unwrap();
        assert_eq!((mount.len(), references.len()), (6, 6));
        for (entry, reference) in mount.iter().zip(references) {
            let path = reference["path"].as_str().unwrap();
            let hash = if path == "writer-image-capacity.json" {
                assert_eq!(entry["bytes"], bytes.len());
                &evidence["capacity_file_sha256"]
            } else {
                &writer["plan"]["projection_sha256"][path]
            };
            assert!(entry["bytes"].as_u64().unwrap() > 0);
            assert_eq!(
                *entry,
                json!({"path":path, "secretRef":reference["secretRef"], "bytes":entry["bytes"], "sha256":hash})
            );
        }
        let expected = &report["expected_writer_projection"];
        assert_eq!(expected["files"].as_array().unwrap().len(), 6);
        assert!(
            expected["files"]
                .as_array()
                .unwrap()
                .contains(&json!("writer-image-capacity.json"))
        );
        assert_eq!(
            evidence["largest_spool_bytes"],
            proposed["largest_spool_bytes"]
        );
        assert_eq!(trial_exercise["samples"][2]["scratch_used_inodes"], 4);
        assert!(
            !report
                .to_string()
                .contains(&scratch.path().display().to_string())
        );
        let (sent, downloaded) = std::sync::mpsc::channel();
        data.hook(Op::Get, "/objects/", move || sent.send(()).unwrap());
        meta.fault(Op::Put, "reader-pins/", Fault::Refuse, 0, 1);
        let mut unexpected = candidate.clone();
        unexpected["step"]["qualified"] = json!(true);
        assert_eq!(
            execute(&unexpected).unwrap_err().code,
            "operation_request_invalid"
        );
        for field in [
            "record",
            "record_sha256",
            "binary_sha256",
            "approval_sha256",
        ] {
            let mut missing = candidate.clone();
            missing["step"].as_object_mut().unwrap().remove(field);
            assert_eq!(
                execute(&missing).unwrap_err().code,
                "operation_request_invalid",
                "{field}"
            );
        }
        for (field, code) in [
            ("approval_sha256", "successor_approval_mismatch"),
            ("record_sha256", "seed_successor_measurement_failed"),
            ("binary_sha256", "seed_successor_measurement_failed"),
        ] {
            let mut stale = candidate.clone();
            stale["step"][field] = json!(sha256_hex(b"different"));
            assert_eq!(execute(&stale).unwrap_err().code, code, "{field}");
        }
        // The seed plus one growth window fits, and so do the data and
        // spools at the ceiling, but a replacement needs its own files too.
        let ceiling = proposed["restore_envelope"]["max_database_bytes"]
            .as_u64()
            .unwrap();
        let restart = write["floor_bytes"].as_u64().unwrap()
            + 3 * (ceiling - restore.database)
            + proposed["overhead_bytes"].as_u64().unwrap()
            + capacity["restart_metadata_bytes"].as_u64().unwrap();
        for (pointer, value) in [
            (
                "/largest_spool_bytes",
                proposed["largest_spool_bytes"].as_u64().unwrap() - 1,
            ),
            (
                "/restore_envelope/max_bundle_bytes",
                crate::server::recovery_bundle::MAX_BYTES - 1,
            ),
            (
                "/restore_envelope/max_database_bytes",
                restore.database + write["growth_bytes"].as_u64().unwrap() - 1,
            ),
            ("/budget_bytes", restore.needed() + (2u64 << 20)),
            ("/budget_bytes", restart - 1),
            ("/free_reserve_bytes", 2u64 << 30),
            ("/free_reserve_bytes", u64::MAX),
            ("/restore_envelope/additional_peak_inodes", u64::MAX),
        ] {
            let mut invalid = proposed.clone();
            *invalid.pointer_mut(pointer).unwrap() = json!(value);
            let err = execute(&with_record(&invalid)).unwrap_err();
            assert_eq!(err.code, "seed_successor_measurement_failed", "{pointer}");
            assert!(
                err.message.contains("writer_image_space_insufficient"),
                "{pointer}"
            );
        }
        assert!(execute(&candidate).is_err(), "the pin fault is still armed");
        assert!(
            downloaded.try_recv().is_err(),
            "no seed payload before admission and pin"
        );
        let mut exact = proposed.clone();
        exact["budget_bytes"] = json!(restart);
        execute(&with_record(&exact)).unwrap();
        downloaded
            .try_recv()
            .expect("the admitted exercise downloaded the image");
        // The controller's lower bound must work as a real trial budget
        // when the ceiling covers exactly one full growth window.
        let minimum = capacity["minimum_budget_bytes"].as_u64().unwrap();
        let grown = restore.database + write["growth_bytes"].as_u64().unwrap();
        exact["restore_envelope"]["max_database_bytes"] = json!(grown);
        exact["largest_spool_bytes"] = json!(grown);
        exact["budget_bytes"] = json!(minimum);
        execute(&with_record(&exact)).unwrap();
        exact["budget_bytes"] = json!(minimum - 1);
        let error = execute(&with_record(&exact)).unwrap_err();
        assert!(error.message.contains("writer_image_space_insufficient"));
        let (approval, name, bytes) = (rest.memory.clone(), approval_name.clone(), saved.clone());
        meta.hook(Op::Put, "reader-pins/", move || {
            approval.set_raw(&name, &bytes)
        });
        assert_eq!(
            execute(&candidate).unwrap_err().code,
            "successor_approval_mismatch"
        );
        assert_eq!(
            execute(&decision).unwrap_err().code,
            "successor_deployment_mismatch",
            "a rewrite of the configuration approval invalidates a prior deployment review"
        );
    }
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert_eq!(stores(), before);
    assert_eq!(record(), second);
    assert_eq!(fs::read(&key).unwrap(), original);
    assert!(
        !measured
            .to_string()
            .contains(&scratch.path().display().to_string())
    );
    for budget in [required - 1, (2u64 << 30) + 1] {
        let mut wrong = measure.clone();
        wrong["step"]["scratch_bytes"] = json!(budget);
        assert_eq!(
            execute(&wrong).unwrap_err().code,
            "seed_successor_capacity_insufficient"
        );
    }
    let mut wrong = measure.clone();
    wrong["step"]["work_dir"] = json!("relative");
    assert!(execute(&wrong).is_err());
    for field in [
        "qualified",
        "encryption_key",
        "approval",
        "authority_revision",
    ] {
        let mut extra = measure.clone();
        extra["step"][field] = json!(true);
        assert_eq!(
            execute(&extra).unwrap_err().code,
            "operation_request_invalid"
        );
    }
    let unmeasurable = tempfile::tempdir().unwrap();
    crate::server::writer_authority::image::inject_free_bytes(unmeasurable.path(), None);
    wrong["step"]["work_dir"] = json!(unmeasurable.path());
    let failure = execute(&wrong).unwrap_err();
    assert_eq!(failure.code, "seed_successor_measurement_failed");
    assert!(failure.message.contains("writer_image_space_insufficient"));
    assert!(
        !failure
            .message
            .contains(&unmeasurable.path().display().to_string())
    );
    assert_eq!(fs::read_dir(unmeasurable.path()).unwrap().count(), 0);
    assert_eq!(stores(), before);
    meta.fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
    let failure = execute(&measure).unwrap_err();
    assert_eq!(failure.code, "seed_successor_measurement_failed");
    let pins = sets.reader_pins().unwrap();
    let [(set, pin)] = pins.as_slice() else {
        panic!("expected the exercise pin to remain");
    };
    assert_eq!(set, &second.record.base.as_ref().unwrap().set_id);
    assert!(failure.message.starts_with(&format!(
        "maintenance_pin_release_failed: cannot release pin {} on {set}: ",
        pin.id
    )));
    assert!(
        !failure
            .message
            .contains(&scratch.path().display().to_string())
    );
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    sets.release_reader(set, &pin.id).unwrap();
    assert_eq!(stores(), before);
    let approval = rest.memory.clone();
    let (name, bytes) = (approval_name.clone(), saved.clone());
    meta.hook(Op::Put, "reader-pins/", move || {
        approval.set_raw(&name, &bytes)
    });
    assert_eq!(
        execute(&measure).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert_eq!(stores(), before);
    assert_eq!(d.ops.journal(op).unwrap(), settled);
    let mut wrong = sizing.clone();
    wrong["step"]["qualified"] = json!(true);
    assert!(execute(&wrong).is_err(), "no caller-set qualification");
    wrong = sizing.clone();
    wrong["step"]["approval"] = draft.clone();
    assert!(execute(&wrong).is_err());
    wrong = sizing.clone();
    wrong["step"]["acknowledgement"] = json!(stale);
    assert!(execute(&wrong).is_err());
    // The approval re-recorded while sizing (same bytes, a new version).
    let (rerecord, archive) = (rest.memory.clone(), data.clone());
    let (name, bytes) = (approval_name.clone(), saved.clone());
    rest.memory.hook(Op::Get, &approval_name, move || {
        archive.hook(Op::Get, "manifest.json", move || {
            rerecord.set_raw(&name, &bytes)
        });
    });
    assert_eq!(
        execute(&sizing).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert_eq!(rest.memory.raw(&approval_name).unwrap(), saved);
    assert_eq!(execute(&sizing).unwrap(), sized);
    rest.memory.set_raw(&approval_name, b"{}");
    assert_eq!(
        execute(&measure).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert_eq!(
        execute(&sizing).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert_eq!(
        execute(&approve).unwrap_err().code,
        "successor_approval_conflict"
    );
    assert_eq!(rest.memory.raw(&approval_name).unwrap(), b"{}");
    rest.memory.set_raw(&approval_name, &saved);
    assert_eq!(execute(&sizing).unwrap(), sized);
    if cfg!(target_arch = "x86_64") {
        let result = execute(&candidate).unwrap();
        let decision = deployment_request(&candidate, &result["bootstrap"]);
        let name = d.ops.name(op, "successor-deployment-approval.json");
        rest.memory.fault(Op::Put, &name, Fault::Before, 0, 1);
        assert!(execute(&decision).is_err());
        assert!(rest.memory.raw(&name).is_none());
        rest.memory.fault(Op::Put, &name, Fault::After, 0, 1);
        let confirmed = execute(&decision).unwrap();
        let retained = rest.memory.raw(&name).unwrap();
        assert_eq!(confirmed["bootstrap"]["stage"], "deployment_reviewed");
        assert_eq!(confirmed["bootstrap"]["qualified"], false);
        assert_eq!(confirmed["bootstrap"]["deployable"], false);
        assert_eq!(
            confirmed["bootstrap"]["deployment_approval_sha256"],
            sha256_hex(&retained)
        );
        let record: Value = serde_json::from_slice(&retained).unwrap();
        assert_eq!(record["operation_id"], *op);
        assert_eq!(record["approval"], decision["step"]["approval"]);
        assert!(record.get("record").is_none());
        assert!(record.get("measurement_line").is_none());
        assert_eq!(execute(&decision).unwrap(), confirmed);
        let deliver = delivery_request(&decision, &confirmed);
        let unchanged = stores();
        check_writer_preflight(
            &d,
            &intent,
            &writer["plan"],
            &deliver,
            connect,
            &rest.memory,
        );
        assert_eq!(stores(), unchanged);
        assert_eq!(
            execute(&deliver).unwrap_err().code,
            "encrypted_capacity_unqualified"
        );
        for field in ["qualified", "actuator", "body", "approval", "secrets"] {
            let mut injected = deliver.clone();
            injected["step"][field] = json!(true);
            assert_eq!(
                execute(&injected).unwrap_err().code,
                "operation_request_invalid"
            );
        }
        for field in ["record", "measurement_line", "deployment_approval_sha256"] {
            let mut drifted = deliver.clone();
            drifted["step"][field] =
                json!(format!("{} ", deliver["step"][field].as_str().unwrap()));
            assert_eq!(
                execute(&drifted).unwrap_err().code,
                "successor_deployment_mismatch"
            );
        }
        assert_eq!(stores(), unchanged);
        rest.memory.set_raw(&name, b"{}");
        assert_eq!(
            execute(&deliver).unwrap_err().code,
            "successor_deployment_mismatch"
        );
        assert_eq!(
            execute(&decision).unwrap_err().code,
            "successor_deployment_conflict"
        );
        assert_eq!(rest.memory.raw(&name).unwrap(), b"{}");
        rest.memory.remove(&name);
        assert_eq!(
            execute(&deliver).unwrap_err().code,
            "successor_deployment_missing"
        );
        assert!(rest.memory.raw(&name).is_none());
        rest.memory.set_raw(&name, &retained);
        let dispatch = d.ops.name(op, "successor-delivery.json");
        assert!(rest.memory.raw(&dispatch).is_none());
        let control = Arc::new(Memory::default());
        let local = |target: &Target| {
            if *target == policy.policy.target {
                return connect(target);
            }
            Ok(Sets::new(
                control.clone(),
                control.clone(),
                false,
                target.prefix.clone(),
            ))
        };
        let admin_dir = &d.locked_admin.as_ref().unwrap().0;
        let preflight = admin_dir.join(aca::preflight_evidence::RECORD);
        let grant = compute_record(&writer["plan"]);
        let environment = grant["environment"].as_str().unwrap();
        let admitted = |arm: &delivery::Arm, digest: &str, version: &str, meter: &Meter<'_>| {
            bootstrap_writer::execute_over(
                &d,
                None,
                op,
                deliver.to_string().as_bytes(),
                local,
                Some(Admission::rehearsal(arm, meter, admin_dir, digest, version).into()),
                || panic!("unexpected probe"),
            )
        };
        let digest = sha256_hex(&retained);
        let version = || d.ops.get(&name).unwrap().unwrap().1;
        let exact = Meter {
            environment: environment.into(),
            current: Box::new(|| 4.0),
        };
        let send = |arm: &delivery::Arm| admitted(arm, &digest, &version(), &exact);
        use delivery::{arm, found, methods, status as reply};
        let absent = arm([]);
        for (other, etag) in [
            (sha256_hex(b"other review"), version()),
            (digest.clone(), "prior-version".into()),
        ] {
            assert_eq!(
                admitted(&absent, &other, &etag, &exact).unwrap_err().code,
                "successor_deployment_mismatch"
            );
        }
        assert_eq!(send(&absent).unwrap_err().code, "projection_missing");
        assert!(methods(&absent).is_empty());
        let mut publish = command.clone();
        publish["step"]["kind"] = json!("publish_pending");
        let publish = || {
            bootstrap_writer::execute(&d, None, op, publish.to_string().as_bytes(), local).unwrap()
        };
        publish();
        let mut app = successor_app(&intent, &writer["plan"]);
        app["properties"]["provisioningState"] = json!("Succeeded");
        let unqualified = arm([reply(404), reply(201)]);
        let result = send(&unqualified);
        assert_eq!(methods(&unqualified), ["GET"], "no current compute grant");
        assert_eq!(result.unwrap_err().code, "qualification_missing");
        assert!(rest.memory.raw(&dispatch).is_none());
        let mut denied_budget = grant.clone();
        denied_budget["budget"]["max_cores_milli"] = json!(999);
        fs::write(&preflight, denied_budget.to_string()).unwrap();
        let over_budget = arm([reply(404), reply(201)]);
        assert_eq!(send(&over_budget).unwrap_err().code, "budget_unapproved");
        assert_eq!(methods(&over_budget), ["GET"]);
        assert!(rest.memory.raw(&dispatch).is_none());
        // A late refusal consumes the intent, but cannot send credentials.
        // Retry then needs only the app read, not spare rollout quota.
        for (late, replace) in [(false, false), (false, true), (true, false), (true, true)] {
            fs::write(&preflight, grant.to_string()).unwrap();
            let reads = std::cell::Cell::new(0);
            let meter = Meter {
                environment: environment.into(),
                current: Box::new(|| {
                    reads.set(reads.get() + 1);
                    if late && reads.get() == 1 {
                        return 4.0;
                    }
                    if replace {
                        fs::write(&preflight, format!("{grant}\n")).unwrap();
                        return 4.0;
                    }
                    4.25
                }),
            };
            let refused = arm([reply(404), reply(201)]);
            let error = admitted(&refused, &digest, &version(), &meter).unwrap_err();
            assert_eq!(methods(&refused), ["GET"]);
            assert_eq!(rest.memory.raw(&dispatch).is_some(), late);
            if late {
                assert_eq!(error.code, "writer_key_delivery_unconfirmed");
                fs::remove_file(&preflight).unwrap();
                let retry = arm([reply(404)]);
                assert_eq!(
                    admitted(&retry, &digest, &version(), &meter)
                        .unwrap_err()
                        .code,
                    "writer_key_delivery_unconfirmed"
                );
                assert_eq!(methods(&retry), ["GET"]);
                rest.memory.remove(&dispatch);
            } else if replace {
                assert_eq!(error.code, "qualification_missing");
            } else {
                assert_eq!(error.code, "quota_exceeded");
            }
            assert_eq!(reads.get(), if late { 2 } else { 1 });
        }
        fs::write(&preflight, grant.to_string()).unwrap();
        let [witness]: [String; 1] = control.names().try_into().unwrap();
        // The usage GET itself may outlive an approval or the Pending witness.
        for late in [false, true] {
            let reads = std::cell::Cell::new(0);
            let meter = Meter {
                environment: environment.into(),
                current: Box::new(|| {
                    reads.set(reads.get() + 1);
                    if !late {
                        rest.memory.set_raw(&name, &retained);
                    } else if reads.get() == 2 {
                        control.remove(&witness);
                    }
                    4.0
                }),
            };
            let refused = arm([reply(404), reply(201)]);
            let error = admitted(&refused, &digest, &version(), &meter).unwrap_err();
            assert_eq!(methods(&refused), ["GET"]);
            assert_eq!(rest.memory.raw(&dispatch).is_some(), late);
            if late {
                assert_eq!(error.code, "writer_key_delivery_unconfirmed");
                assert_eq!(reads.get(), 2);
                rest.memory.remove(&dispatch);
                publish();
            } else {
                assert_eq!(error.code, "successor_deployment_mismatch");
                assert_eq!(reads.get(), 1);
            }
        }
        let existing = arm([found(&app)]);
        assert_eq!(
            send(&existing).unwrap_err().code,
            "writer_key_delivery_target_unproven"
        );
        assert_eq!(methods(&existing), ["GET"]);
        let mut denied = arm([reply(404)]);
        denied.unassociated = true;
        assert_eq!(
            send(&denied).unwrap_err().code,
            "identity_association_unproven"
        );
        assert_eq!(methods(&denied), ["GET"]);
        assert!(rest.memory.raw(&dispatch).is_none());
        rest.memory.fault(Op::Put, &dispatch, Fault::Before, 0, 1);
        let refused = arm([reply(404)]);
        assert!(send(&refused).is_err());
        assert_eq!(methods(&refused), ["GET"]);
        assert!(rest.memory.raw(&dispatch).is_none());
        rest.memory.fault(Op::Put, &dispatch, Fault::After, 0, 1);
        let lost = arm([reply(404), reply(404)]);
        assert_eq!(
            send(&lost).unwrap_err().code,
            "writer_key_delivery_unconfirmed"
        );
        assert_eq!(methods(&lost), ["GET", "GET"]);
        let consumed = rest.memory.raw(&dispatch).unwrap();
        let retry = arm([reply(404)]);
        assert!(send(&retry).is_err());
        assert_eq!(methods(&retry), ["GET"]);
        // Independent crash scenarios start from the same pre-dispatch state.
        // Neither an identical replacement before first readback nor one
        // during final Pending validation belongs to this create.
        for before_readback in [true, false] {
            rest.memory.remove(&dispatch);
            let (store, key, same) = (rest.memory.clone(), dispatch.clone(), consumed.clone());
            let next = if before_readback {
                rest.memory.clone()
            } else {
                control.clone()
            };
            let on_read = if before_readback {
                dispatch.clone()
            } else {
                "projection.json".into()
            };
            rest.memory.hook(Op::Put, &dispatch, move || {
                next.hook(Op::Get, &on_read, move || store.set_raw(&key, &same));
            });
            let replaced = arm([reply(404), reply(201)]);
            assert_eq!(
                send(&replaced).unwrap_err().code,
                "writer_key_delivery_intent_mismatch"
            );
            assert_eq!(methods(&replaced), ["GET"]);
            assert_eq!(rest.memory.raw(&dispatch).unwrap(), consumed);
        }
        for during_readback in [false, true] {
            rest.memory.remove(&dispatch);
            let (store, key) = (rest.memory.clone(), dispatch.clone());
            let (projection, path) = (control.clone(), witness.clone());
            rest.memory.hook(Op::Put, &dispatch, move || {
                let withdraw = move || projection.remove(&path);
                if during_readback {
                    store.hook(Op::Get, &key, withdraw);
                } else {
                    withdraw();
                }
            });
            let withdrawn = arm([reply(404), reply(201)]);
            assert_eq!(send(&withdrawn).unwrap_err().code, "projection_missing");
            assert_eq!(methods(&withdrawn), ["GET"]);
            assert_eq!(rest.memory.raw(&dispatch).unwrap(), consumed);
            publish();
        }
        let retried = arm([reply(404)]);
        assert!(send(&retried).is_err());
        assert_eq!(methods(&retried), ["GET"]);
        // The final intent read can outlive the Pending observation.
        // A withdrawal here must still stop the credential-bearing PUT.
        rest.memory.remove(&dispatch);
        let (store, key) = (rest.memory.clone(), dispatch.clone());
        let (projection, path) = (control.clone(), witness.clone());
        rest.memory.hook(Op::Put, &dispatch, move || {
            let again = store.clone();
            let next = key.clone();
            store.hook(Op::Get, &key, move || {
                again.hook(Op::Get, &next, move || projection.remove(&path));
            });
        });
        let late = arm([reply(404), reply(201)]);
        let result = send(&late);
        assert_eq!(methods(&late), ["GET"], "withdrawn Pending reached ARM");
        assert_eq!(result.unwrap_err().code, "writer_key_delivery_unconfirmed");
        assert_eq!(rest.memory.raw(&dispatch).unwrap(), consumed);
        publish();
        let retry = arm([reply(404)]);
        assert!(send(&retry).is_err());
        assert_eq!(methods(&retry), ["GET"]);
        rest.memory.remove(&dispatch);
        let (review_store, review_name, same) =
            (rest.memory.clone(), name.clone(), retained.clone());
        rest.memory.hook(Op::Put, &dispatch, move || {
            review_store.set_raw(&review_name, &same)
        });
        let changed = arm([reply(404)]);
        assert_eq!(
            send(&changed).unwrap_err().code,
            "successor_deployment_mismatch"
        );
        assert_eq!(methods(&changed), ["GET"]);
        assert_eq!(rest.memory.raw(&dispatch).unwrap(), consumed);
        let changed = arm([]);
        assert_eq!(
            send(&changed).unwrap_err().code,
            "writer_key_delivery_intent_mismatch"
        );
        assert!(methods(&changed).is_empty());
        rest.memory.remove(&dispatch);
        publish();
        let lost = arm([reply(404), Err(indeterminate())]);
        assert_eq!(
            send(&lost).unwrap_err().code,
            "writer_key_delivery_unconfirmed"
        );
        assert_eq!(methods(&lost), ["GET", "PUT"]);
        let retry = arm([found(&app)]);
        assert_eq!(
            send(&retry).unwrap()["bootstrap"]["stage"],
            "writer_names_present"
        );
        assert_eq!(methods(&retry), ["GET"]);
        // Reconciliation must also bracket the final Pending check.
        let (store, key) = (rest.memory.clone(), dispatch.clone());
        let same = store.raw(&key).unwrap();
        let projection = control.clone();
        rest.memory.hook(Op::Get, &dispatch, move || {
            projection.hook(Op::Get, &witness, move || store.set_raw(&key, &same));
        });
        let replaced = arm([found(&app)]);
        assert_eq!(
            send(&replaced).unwrap_err().code,
            "writer_key_delivery_intent_mismatch"
        );
        assert_eq!(methods(&replaced), ["GET"]);
        app["tags"][aca::OWNER_TAG] = json!("foreign");
        let drift = arm([found(&app)]);
        assert_eq!(
            send(&drift).unwrap_err().code,
            "writer_key_delivery_target_unproven"
        );
        assert_eq!(methods(&drift), ["GET"]);
        fs::remove_file(preflight).unwrap();
    }
    assert!(
        status(&d, op).unwrap()["next_step"]
            .as_str()
            .unwrap()
            .contains("retain custody")
    );
    assert_eq!(settled.steps.len(), 3);
    assert_eq!(run(Some(&ack)).unwrap(), Outcome::Transferred(done.clone()));
    assert!(run(Some(&stale)).is_err());
    assert!(run(None).is_err());
    assert_eq!(record(), second);
    assert_eq!(d.ops.journal(op).unwrap(), settled);
    assert_eq!(d.ops.delivered(op).unwrap().credential_id, validator);
    assert_eq!(fs::read(&key).unwrap(), original);
    assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
    assert!(d.ops.terminal(op).unwrap().is_none());
    // A settled replay is current authority only while the exact phase-two
    // reservation claim still holds: a sealed record alone is history.
    let claims: Vec<_> = rest
        .memory
        .names()
        .into_iter()
        .filter(|name| name.contains("failover-reservations/"))
        .collect();
    let [claim] = claims.as_slice() else {
        panic!("{claims:?}")
    };
    let (directory, file) = claim.rsplit_once('/').unwrap();
    let claimed: u64 = file.strip_suffix(".json").unwrap().parse().unwrap();
    let newer = format!("{directory}/{:020}.json", claimed + 1);
    let guarded = || meta.raw(&format!("{}{}", policy.policy.target.prefix, guard::OBJECT));
    let failover = || {
        let names = rest.memory.names();
        names
            .into_iter()
            .filter(|name| name.contains("failover-"))
            .map(|name| {
                let bytes = rest.memory.raw(&name);
                (name, bytes)
            })
            .collect::<Vec<_>>()
    };
    let custody = guarded();
    let phase_two = failover();
    rest.memory.set_raw(&newer, b"superseding");
    assert_eq!(
        run(Some(&ack)).unwrap_err().code,
        "transfer_acknowledgement_mismatch",
        "a superseded claim must not replay T"
    );
    assert!(execute(&command).is_err());
    assert!(execute(&launch).is_err());
    assert!(execute(&approve).is_err());
    assert!(execute(&sizing).is_err());
    rest.memory.remove(&newer);
    let held = rest.memory.raw(claim).unwrap();
    rest.memory.remove(claim);
    assert_eq!(
        run(Some(&ack)).unwrap_err().code,
        "transfer_refused",
        "a missing claim must not replay T"
    );
    rest.memory.set_raw(claim, b"{}");
    assert!(run(Some(&ack)).is_err(), "nor a corrupt one");
    rest.memory.set_raw(claim, &held);
    assert_eq!(failover(), phase_two);
    assert_eq!(record(), second);
    assert_eq!(guarded(), custody);
    assert_eq!(d.ops.journal(op).unwrap(), settled);
    assert_eq!(run(Some(&ack)).unwrap(), Outcome::Transferred(done.clone()));
    assert_eq!(execute(&sizing).unwrap(), sized);
    let guard_name = format!("{}{}", policy.policy.target.prefix, guard::OBJECT);
    let during_review = meta.clone();
    rest.memory.hook(Op::Put, &approval_name, move || {
        during_review.set_raw(&guard_name, &during_review.raw(&guard_name).unwrap());
    });
    assert!(execute(&approve).is_err(), "guard changed during approval");
    assert_eq!(
        execute(&approve).unwrap_err().code,
        "successor_approval_mismatch"
    );
    assert_eq!(
        execute(&sizing).unwrap_err().code,
        "successor_approval_mismatch",
        "the recorded approval no longer binds the current guard"
    );
    assert_eq!(rest.memory.raw(&approval_name).unwrap(), saved);
    let owner = format!("{}owner.json", policy.policy.target.prefix);
    meta.set_raw(&owner, &meta.raw(&owner).unwrap());
    assert!(run(Some(&ack)).is_err(), "owner ETag must remain pinned");
    assert!(execute(&launch).is_err());
    assert!(execute(&sizing).is_err());
    assert_eq!(record(), second);
    assert_eq!(d.ops.journal(op).unwrap(), settled);
}

/// ITEM-010: sizing states only the documented allowance of an exact
/// supported Consumption writer with an EmptyDir data volume, and refuses
/// any other size or a writer phase beyond that allowance.
#[test]
fn writer_capacity_is_bounded_to_supported_consumption_sizes() {
    use crate::server::cloud_backup::archive::RestorePlan;
    let size = |body: &Value, restore: &RestorePlan| capacity(body, restore, 1 << 20, None);
    let body = |resources: Value| {
        json!({"properties":{"template":{
            "containers":[{"image":"example.azurecr.io/vlite@sha256:00","resources":resources}],
            "volumes":[{"name":"data","storageType":"EmptyDir"}]}}})
    };
    let restore = RestorePlan {
        database: 1 << 20,
        bundle: 4096,
        segments: 512,
    };
    for (resources, allowance) in [
        (json!({"cpu": 0.25, "memory": "0.5Gi"}), 1u64 << 30),
        (json!({"cpu": 0.5, "memory": "1Gi"}), 2 << 30),
        (json!({"cpu": 1, "memory": "2Gi"}), 4 << 30),
        (json!({"cpu": 2, "memory": "4Gi"}), 8 << 30),
    ] {
        let sized = size(&body(resources.clone()), &restore).unwrap();
        assert_eq!(sized["writer"]["cpu"], resources["cpu"]);
        assert_eq!(sized["writer"]["emptydir_allowance_bytes"], allowance);
        assert_eq!(sized["restore"]["restored_bytes"], (1 << 20) + 512);
        assert_eq!(sized["restore"]["floor_bytes"], restore.needed());
        assert_eq!(sized["headroom_bytes"], allowance - restore.needed());
    }
    let unsupported = |body: &Value| size(body, &restore).unwrap_err().code;
    for resources in [
        json!({"cpu": 0.75, "memory": "1.5Gi"}),
        json!({"cpu": 0.5, "memory": "2Gi"}),
        json!({"cpu": "0.5", "memory": "1Gi"}),
        json!({"cpu": 4, "memory": "8Gi"}),
        json!({"cpu": 0.5}),
        json!({"cpu": 0.5, "memory": "1Gi", "ephemeralStorage": "1Gi"}),
        json!({"cpu": 0.5, "memory": "1Gi", "CPU": 0.25}),
    ] {
        assert_eq!(
            unsupported(&body(resources)),
            "seed_successor_capacity_unsupported"
        );
    }
    let supported = body(json!({"cpu": 0.5, "memory": "1Gi"}));
    let mut changed = supported.clone();
    changed["properties"]["workloadProfileName"] = json!("D4");
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    changed = supported.clone();
    changed["properties"]["WorkloadProfileName"] = json!("D4");
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    changed = supported.clone();
    changed["properties"]["template"]["initContainers"] = json!([{"name":"restore"}]);
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    changed = supported.clone();
    changed["properties"]["template"]["volumes"][0]["storageType"] = json!("AzureFile");
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    // Secret projections may accompany `data`; no other disk volume may.
    let secret = json!({"name":"seed-token","storageType":"Secret","secrets":[]});
    changed = supported.clone();
    changed["properties"]["template"]["volumes"]
        .as_array_mut()
        .unwrap()
        .push(secret.clone());
    assert!(size(&changed, &restore).is_ok());
    for extra in [
        json!({"name":"scratch","storageType":"EmptyDir"}),
        json!({"name":"share","storageType":"AzureFile","storageName":"s"}),
    ] {
        let mut more = changed.clone();
        more["properties"]["template"]["volumes"]
            .as_array_mut()
            .unwrap()
            .push(extra);
        assert_eq!(unsupported(&more), "seed_successor_capacity_unsupported");
    }
    changed["properties"]["template"]["volumes"] = json!([secret]);
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    changed = supported.clone();
    let sidecar = changed["properties"]["template"]["containers"][0].clone();
    changed["properties"]["template"]["containers"]
        .as_array_mut()
        .unwrap()
        .push(sidecar);
    assert_eq!(unsupported(&changed), "seed_successor_capacity_unsupported");
    let smallest = body(json!({"cpu": 0.25, "memory": "0.5Gi"}));
    // Restore fits, but a write may need the old baseline and a new spool
    // alongside the restored database, even before any journal overhead.
    let mut rollover = RestorePlan {
        database: 350 << 20,
        bundle: 4096,
        segments: 0,
    };
    assert!(rollover.needed() < 1 << 30);
    assert_eq!(
        size(&smallest, &rollover).err().map(|error| error.code),
        Some("seed_successor_capacity_insufficient")
    );
    assert!(size(&supported, &rollover).is_ok());
    // Each metered byte needs space in the database and its replacement spool.
    rollover.database = 256 << 20;
    let sized = capacity(&smallest, &rollover, 0, None).unwrap();
    let growth = ((1u64 << 30)
        - sized["before_download"]["additional_bytes"]
            .as_u64()
            .unwrap())
        / 2;
    // This fills the entire tier at download. No possible capacity
    // record could also restart the writer after it grows.
    for growth in [growth, growth + 1, u64::MAX] {
        assert_eq!(
            capacity(&smallest, &rollover, growth, None)
                .unwrap_err()
                .code,
            "seed_successor_capacity_insufficient"
        );
    }
    // A full growth window adds to the database and both spools on
    // restart, as well as to the first write and its replacement copy.
    let initial = sized["first_write"]["floor_bytes"].as_u64().unwrap();
    let setup = crate::server::writer_authority::ClaimedAttempt::RESTART_METADATA_BYTES + (2 << 20);
    let growth = ((1u64 << 30) - initial - setup) / 5;
    let sized = capacity(&smallest, &rollover, growth, None).unwrap();
    assert_eq!(sized["minimum_budget_bytes"], initial + setup + 5 * growth);
    assert_eq!(
        capacity(&smallest, &rollover, growth + 1, None)
            .unwrap_err()
            .code,
        "seed_successor_capacity_insufficient"
    );
    let large = body(json!({"cpu": 2, "memory": "4Gi"}));
    rollover.database = crate::server::cloud_backup::MAX_DATABASE_BYTES;
    assert!(capacity(&large, &rollover, 0, None).is_ok());
    rollover.database -= 1;
    // The first snapshot fits, but the replacement's next spool cannot.
    assert_eq!(
        capacity(&large, &rollover, 1, None).unwrap_err().code,
        "seed_successor_capacity_insufficient"
    );
    // A dominant restore and the mandatory setup may fill the tier exactly.
    let mut exact = RestorePlan {
        database: 100,
        bundle: (1 << 30) - 300 - (64 << 20) - setup,
        segments: 50,
    };
    let sized = size(&smallest, &exact).unwrap();
    assert_eq!(sized["minimum_budget_bytes"], 1u64 << 30);
    assert_eq!(sized["headroom_bytes"], setup);
    exact.bundle += 1;
    assert_eq!(
        size(&smallest, &exact).unwrap_err().code,
        "seed_successor_capacity_insufficient"
    );
    exact.database = u64::MAX;
    assert_eq!(
        size(&supported, &exact).unwrap_err().code,
        "seed_successor_capacity_insufficient"
    );
}

#[test]
#[ignore = "tests/ha_tenant_installer.py supplies isolated loopback Blob containers"]
fn encrypted_create_reopens_its_original_slot_and_archive_on_azurite() {
    exercise_create("bootstrap", false);
}

#[test]
#[ignore = "tests/ha_tenant_installer.py supplies the ordinary binary, Docker and loopback Blob containers"]
fn generated_successor_starts_an_encrypted_pending_writer() {
    exercise_create("ordinary", true);
}

#[test]
#[ignore = "tests/ha_tenant_installer.py supplies isolated loopback Blob containers"]
fn dedicated_create_records_one_reader_after_authenticated_writer_readiness() {
    exercise_create(dedicated::DEPLOYMENT, false);
}

fn exercise_create(deployment: &str, ordinary: bool) {
    use crate::server::{
        cloud_backup::Cond,
        secret_projection::SecretProjection,
        writer_authority::image::{self, membership::Membership},
    };
    use seed::{SeedKeySource, custody::runtime};
    let connect = local_sets;
    let control: Target = serde_json::from_value(json!({
        "account":"controlaccount","container":"control-projection",
        "coordination_container":"control-coordination","prefix":format!("{deployment}/")
    }))
    .unwrap();
    let dir = seed_tests::private_dir();
    let reopen = || {
        let (store, prefix) = connect(&control).unwrap().coordination();
        let (object, operations) = Deployments::names(&prefix, "state.json");
        let mut d = lock_admin(Deployments::new(store, &object, &operations), dir.path());
        if deployment == dedicated::DEPLOYMENT {
            dedicated::configure(&mut d);
        }
        d
    };
    let mut rest = fixture_with(false, Some(TOKEN));
    let admin = reopen();
    admin.objects.create(rest.snapshot(), NOW).unwrap();
    let intent;
    let validator_token;
    let mut input;
    let op;
    let tenant;
    let published;
    let writer_review;
    let capacity_review;
    let live_approval;
    let live_measurement;
    let live_deployment;
    let live_revision;
    let spent;
    let live_scratch = tempfile::tempdir().unwrap();
    {
        let d = Arc::new(with_pending_watch(admin));
        assert!(
            d.loopback
                .set(bootstrap_writer::Loopback {
                    connect: Box::new(local_sets),
                    probe: Box::new(|| panic!("no probe during review")),
                    usages: Box::new(|| Box::new(Meter {
                        environment: STORAGE.split_once("/storages/").unwrap().0.into(),
                        current: Box::new(|| 4.0),
                    })),
                })
                .is_ok()
        );
        let log = Arc::new(audit::Log::open(dir.path()).unwrap());
        let admin = dir.path().to_owned();
        d.start_publications_over(Some(log.clone()), move || model_overlay(&admin))
            .unwrap();
        let admin = dir.path().to_owned();
        let refresh_log = log.clone();
        let (send, completed) = std::sync::mpsc::channel();
        d.start_pending_over(
            |_, _| panic!("no legacy installer"),
            move |d, op, renewal| {
                let result = bootstrap_writer::refresh(d, Some(&refresh_log), op, renewal, |t| {
                    bootstrap_writer::controller_archive(d, t, renewal.controller(d)?)
                });
                send.send(result.as_ref().err().map(|e| e.code)).unwrap();
                result
            },
            move || model_overlay(&admin),
        )
        .unwrap();
        (intent, input, validator_token) = issue_with_validator(&mut rest, d.clone(), deployment);
        op = &intent.operation_id;
        tenant = &intent.tenant_id;
        rest.app = crate::server::configured_routes(
            rest.service.clone().with_tenant_deployments(d.clone()),
        );
        let admin = dir.path().to_owned();
        let rt = tokio::runtime::Builder::new_current_thread()
            .on_thread_start(move || model_overlay(&admin))
            .enable_all()
            .build()
            .unwrap();
        let path = format!("/v1/admin/tenant-deployment-operations/{op}?seed_review=true");
        let review_path = format!("/v1/admin/tenant-deployment-operations/{op}?writer_review=true");
        let capacity_path =
            format!("/v1/admin/tenant-deployment-operations/{op}?capacity_review=true");
        let compute_path =
            format!("/v1/admin/tenant-deployment-operations/{op}?compute_review=true");
        assert_eq!(
            rt.block_on(rest.call_as(None, "GET", &compute_path, None))
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            rt.block_on(rest.call_as(None, "GET", &capacity_path, None))
                .0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            rt.block_on(rest.call_as(None, "GET", &review_path, None)).0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            rt.block_on(rest.call_as(None, "GET", &path, None)).0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            rt.block_on(rest.call("GET", &path, None)).0,
            StatusCode::CONFLICT
        );
        assert_eq!(d.ops.journal(op).unwrap().steps.len(), 1);
        assert!(matches!(hold_admin_dir(dir.path(), ""), Err(e) if e.code == "admin_dir_busy"));
        let mut grant = publication_decision(&intent, &input);
        grant["watch_configuration"] = json!(true);
        let grant = grant.to_string();
        let approval = dir.path().join(format!("tenant-publication-{op}.json"));
        let temp = dir.path().join("publication.tmp");
        fs::write(&temp, &grant).unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(temp, &approval).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !matches!(
            d.ops.journal(op).unwrap().steps.get(1).map(|s| &s.outcome),
            Some(StepOutcome::Settled { .. })
        ) {
            assert!(
                std::time::Instant::now() < deadline,
                "no scheduled publication"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        std::thread::sleep(PENDING_INTERVAL + std::time::Duration::from_millis(500));
        let before = d.ops.read_journal(op).unwrap();
        let (status, reply) = rt.block_on(rest.call("GET", &path, None));
        assert_eq!(status, StatusCode::OK, "{}", reply["error"]);
        assert_eq!(reply["operation"], rt.block_on(rest.status(op)));
        let inspected = reply["seed_review"].clone();
        assert_eq!(inspected["report"]["scope_id"], *tenant);
        assert_eq!(
            reply["operation"]["observed"]["credential_delivery"]["acknowledged"],
            true
        );
        assert_eq!(inspected["report"]["archived"]["sequence"], "0");
        assert_eq!(inspected["report"]["epoch"], "1");
        assert_eq!(inspected["report"]["archived"]["epoch"], "1");
        assert_eq!(inspected["report"]["loss"], json!({"kind":"unknown"}));
        assert_eq!(rt.block_on(rest.call("GET", &path, None)).1, reply);
        assert_eq!(d.ops.read_journal(op).unwrap(), before);
        let entries = log.tail(20).unwrap();
        let events: Vec<_> = entries
            .iter()
            .filter(|e| e["actor"] == "worker:writer-publication")
            .collect();
        assert_eq!(events.len(), 1, "settled publication must quiesce");
        let mut event = events[0].clone();
        assert!(
            event
                .as_object_mut()
                .unwrap()
                .remove("unix_ms")
                .unwrap()
                .is_u64()
        );
        assert_eq!(
            event,
            json!({
                "event":"tenant_deployment_action", "operation_id":op,
                "actor":"worker:writer-publication", "action":"bootstrap-writer-publish",
                "approval_sha256":sha256_hex(grant.as_bytes())
            })
        );
        assert_eq!(d.ops.journal(op).unwrap().steps.len(), 2);
        assert!(reserved_create(&d.objects.read().unwrap().0, &intent));
        assert!(d.ops.terminal(op).unwrap().is_none());
        assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
        let target: Target = serde_json::from_value(input["policy"]["target"].clone()).unwrap();
        assert_eq!(
            connect(&target)
                .unwrap()
                .read_authority()
                .unwrap()
                .unwrap()
                .record
                .epoch,
            1
        );
        let publish = || {
            bootstrap_writer::execute(&d, Some(&log), op, input.to_string().as_bytes(), connect)
                .unwrap()
        };
        published = publish();
        assert_eq!(published, publish());
        let mut expected = published["bootstrap"]["report"].clone();
        expected["epoch"] = json!("1");
        expected["archived"]["epoch"] = json!("1");
        expected["archived"]["sequence"] = json!("0");
        assert_eq!(
            inspected,
            json!({"report":expected, "acknowledgement":published["bootstrap"]["acknowledgement"]})
        );
        let check_locked = || {
            assert!(matches!(hold_admin_dir(dir.path(), ""), Err(e) if e.code == "admin_dir_busy"));
        };
        check_locked();
        assert_eq!(
            rt.block_on(rest.call("GET", &review_path, None)).0,
            StatusCode::CONFLICT
        );
        assert_eq!(d.ops.read_journal(op).unwrap(), before);
        let decision = transfer_decision(&intent, &inspected["acknowledgement"]).to_string();
        let temp = dir.path().join("decision.tmp");
        fs::write(&temp, &decision).unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(temp, dir.path().join(format!("tenant-transfer-{op}.json"))).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !matches!(
            d.ops.journal(op).unwrap().steps.get(2).map(|s| &s.outcome),
            Some(StepOutcome::Settled { .. })
        ) {
            assert!(std::time::Instant::now() < deadline, "no local transfer");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(
            rt.block_on(rest.call("GET", &path, None)).0,
            StatusCode::CONFLICT
        );
        let status = rt.block_on(rest.status(op));
        check_locked();
        assert_eq!(status["observed"]["journal_steps"], 3);
        assert_eq!(status["observed"]["uncertain_steps"], 0);
        assert_eq!(status["observed"]["terminal"], false);
        assert_eq!(status["observed"]["routed"], false);
        assert_eq!(status["observed"]["reserved"], true);
        let settled = d.ops.read_journal(op).unwrap();
        let (code, preview) = rt.block_on(rest.call("GET", &review_path, None));
        assert_eq!(code, StatusCode::OK, "{}", preview["error"]);
        assert_eq!(preview["operation"], status);
        assert_eq!(preview, rt.block_on(rest.call("GET", &review_path, None)).1);
        assert!(preview.get("seed_review").is_none());
        writer_review = preview["writer_review"].clone();
        assert_eq!(d.ops.read_journal(op).unwrap(), settled);
        let name = d.ops.name(op, "successor-approval.json");
        assert!(d.ops.get(&name).unwrap().is_none());
        for kind in ["publish_pending", "probe_writer"] {
            let mut step = input.clone();
            step["step"] = json!({"kind":kind, "acknowledgement":inspected["acknowledgement"]});
            assert_eq!(
                bootstrap_writer::execute(&d, None, op, step.to_string().as_bytes(), connect)
                    .unwrap_err()
                    .code,
                "successor_approval_missing"
            );
        }
        let mut configuration = configuration_decision(&intent, &grant, &decision, &writer_review);
        configuration["watch_capacity"] = json!(true);
        let configuration = configuration.to_string();
        let temp = dir.path().join("configuration.tmp");
        fs::write(&temp, &configuration).unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(
            temp,
            dir.path().join(format!("tenant-configuration-{op}.json")),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        live_approval = loop {
            if let Some(record) = d.ops.get(&name).unwrap() {
                break record;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no configuration approval"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        assert!(!live_approval.1.trim().is_empty());
        let authority = connect(&target).unwrap().read_authority().unwrap();
        let source_version = d.objects.read().unwrap().1;
        let (code, response) = rt.block_on(rest.call("GET", &capacity_path, None));
        assert_eq!(code, StatusCode::OK, "{}", response["error"]);
        assert_eq!(response["operation"], status);
        capacity_review = response["capacity_review"].clone();
        let mut plan = input.clone();
        plan["step"] = json!({"kind":"writer_plan","acknowledgement":published["bootstrap"]["acknowledgement"]});
        let plan =
            bootstrap_writer::execute(&d, None, op, plan.to_string().as_bytes(), connect).unwrap();
        let preflight = dir.path().join(aca::preflight_evidence::RECORD);
        fs::create_dir_all(preflight.parent().unwrap()).unwrap();
        fs::write(
            &preflight,
            compute_record(&plan["bootstrap"]["plan"]).to_string(),
        )
        .unwrap();
        let (code, checked) = rt.block_on(rest.call("GET", &compute_path, None));
        fs::remove_file(preflight).unwrap();
        assert_eq!(code, StatusCode::OK, "{}", checked["error"]);
        assert_eq!(checked["operation"], status);
        assert_eq!(
            checked["compute_review"]["approval_sha256"],
            capacity_review["approval_sha256"]
        );
        assert_eq!(
            checked["compute_review"]["peak"],
            json!({"apps":1,"cores_milli":1000,"memory_mib":2048})
        );
        assert_eq!(d.ops.get(&name).unwrap().unwrap(), live_approval);
        assert_eq!(
            connect(&target).unwrap().read_authority().unwrap(),
            authority
        );
        assert_eq!(d.objects.read().unwrap().1, source_version);
        assert_eq!(d.ops.read_journal(op).unwrap(), settled);
        assert_eq!(rt.block_on(rest.status(op)), status);
        assert!(seed::custody::first_writer::initialization_unused(&d.ops, op).unwrap());
        check_locked();
        assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
        assert_eq!(
            connect(&target)
                .unwrap()
                .read_authority()
                .unwrap()
                .unwrap()
                .record
                .epoch,
            2
        );
        assert!(completed.recv_timeout(PENDING_INTERVAL * 2).is_err());
        assert!(seed::custody::first_writer::initialization_unused(&d.ops, op).unwrap());
        let request = live_capacity_request(
            op,
            &configuration,
            &inspected["acknowledgement"],
            &live_approval,
            live_scratch.path(),
        );
        let install = |kind: &str, document: &Value| {
            let temp = dir.path().join("decision.tmp");
            fs::write(&temp, document.to_string()).unwrap();
            fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
            fs::rename(temp, dir.path().join(format!("tenant-{kind}-{op}.json"))).unwrap();
        };
        let deployment = d.ops.name(op, "successor-deployment-approval.json");
        let measured = dir.path().join(format!("tenant-measured-{op}.json"));
        install("capacity", &request);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !measured.exists() {
            assert!(std::time::Instant::now() < deadline, "no live measurement");
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let bytes = fs::read(measured).unwrap();
        live_measurement = serde_json::from_slice::<Value>(&bytes).unwrap();
        let report = &live_measurement["bootstrap"];
        assert_eq!(report["stage"], "capacity_measured");
        assert_eq!(
            report["requirements"]["approval_sha256"],
            capacity_review["approval_sha256"]
        );
        regenerate_capacity(&request, report);
        assert_eq!(fs::read_dir(live_scratch.path()).unwrap().count(), 0);
        assert!(d.ops.get(&deployment).unwrap().is_none());
        check_locked();
        install(
            "deployment",
            &json!({
                "schema":"vlite.local-writer-deployment/1", "operation_id":op,
                "capacity_sha256":sha256_hex(request.to_string().as_bytes()),
                "measured_sha256":sha256_hex(&bytes), "approval":report["deployment_draft"]
            }),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        live_deployment = loop {
            if let Some(record) = d.ops.get(&deployment).unwrap() {
                break record;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no live deployment review"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        // The review record is visible before its final validation releases
        // the seed lock. Don't race that validation with the first renewal.
        drop(d.seed_lock(op).unwrap().lock().unwrap());
        assert!(!live_deployment.1.trim().is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&live_deployment.0).unwrap()["approval"],
            report["deployment_draft"]
        );
        check_locked();
        assert!(seed::custody::first_writer::initialization_unused(&d.ops, op).unwrap());
        assert_eq!(
            connect(&target).unwrap().read_authority().unwrap(),
            authority
        );
        assert_eq!(d.objects.read().unwrap().1, source_version);
        assert_eq!(d.ops.read_journal(op).unwrap(), settled);
        assert_eq!(rt.block_on(rest.status(op)), status);
        let pending = pending_decision(&intent, &configuration, &live_approval).to_string();
        let temp = dir.path().join("pending.tmp");
        fs::write(&temp, &pending).unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(temp, dir.path().join(format!("tenant-pending-{op}.json"))).unwrap();
        let completion = || {
            assert_eq!(
                completed
                    .recv_timeout(std::time::Duration::from_secs(60))
                    .unwrap(),
                None
            );
            check_locked();
        };
        completion();
        let marker = d.ops.name(op, "successor-pending-initialization.json");
        spent = d.ops.get(&marker).unwrap().unwrap();
        completion();
        d.stop_pending();
        assert_eq!(d.ops.get(&marker).unwrap().unwrap(), spent);
        let Payload::Create {
            archive_target: Some(archive),
            ..
        } = &intent.payload
        else {
            panic!("expected paired create")
        };
        let destination = archive.control_projection.as_ref().unwrap();
        let (store, prefix) = connect(&Target {
            account: destination.account.clone(),
            container: destination.container.clone(),
            coordination_container: destination.coordination_container.clone(),
            prefix: destination.prefix.clone(),
            ..target.clone()
        })
        .unwrap()
        .coordination();
        let witness = store
            .get(&format!("{prefix}{}", runtime::CONTROL_OBJECT), 65_536)
            .unwrap();
        let projection: projection::Projection = serde_json::from_slice(&witness.bytes).unwrap();
        live_revision = projection.witness_revision();
        assert!(live_revision >= 2);
        assert_eq!(projection.pending_operation(), Some(op.as_str()));
        assert_eq!(d.ops.read_journal(op).unwrap(), settled);
        assert_eq!(rt.block_on(rest.status(op)), status);
        let events = log.tail(20).unwrap();
        for (actor, action) in [
            (
                "worker:writer-initialization",
                "bootstrap-writer-initialize-pending",
            ),
            ("worker:writer-renewal", "bootstrap-writer-renew-pending"),
        ] {
            let attempts: Vec<_> = events.iter().filter(|e| e["actor"] == actor).collect();
            assert_eq!(
                attempts.len(),
                if actor == "worker:writer-initialization" {
                    1
                } else {
                    live_revision as usize - 1
                }
            );
            for event in attempts {
                assert_eq!(event["action"], action);
                assert_eq!(event["operation_id"], *op);
                assert_eq!(event["decision_sha256"], sha256_hex(pending.as_bytes()));
                assert_eq!(event["approval_sha256"], sha256_hex(&live_approval.0));
                assert_eq!(event.as_object().unwrap().len(), 7);
            }
        }
        let approvals: Vec<_> = log
            .tail(20)
            .unwrap()
            .into_iter()
            .filter(|e| e["actor"] == "operator:local-writer-configuration")
            .collect();
        assert_eq!(approvals.len(), 1);
        let mut event = approvals[0].clone();
        assert!(
            event
                .as_object_mut()
                .unwrap()
                .remove("unix_ms")
                .unwrap()
                .is_u64()
        );
        assert_eq!(
            event,
            json!({
                "event":"tenant_deployment_action", "operation_id":op,
                "actor":"operator:local-writer-configuration",
                "action":"bootstrap-writer-approve-configuration",
                "approval_sha256":sha256_hex(configuration.as_bytes()),
                "transfer_sha256":sha256_hex(decision.as_bytes()),
                "publication_sha256":sha256_hex(grant.as_bytes())
            })
        );
        let events: Vec<_> = log
            .tail(20)
            .unwrap()
            .into_iter()
            .filter(|e| e["actor"] == "operator:local-writer-transfer")
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["operation_id"], *op);
        assert_eq!(events[0]["action"], "bootstrap-writer-transfer");
        assert_eq!(
            events[0]["publication_sha256"],
            sha256_hex(grant.as_bytes())
        );
        assert_eq!(
            events[0]["approval_sha256"],
            sha256_hex(decision.as_bytes())
        );
        rest.app = Router::new();
    }
    let execute = |value: &Value| {
        let d = reopen();
        let log = audit::Log::open(dir.path()).unwrap();
        bootstrap_writer::execute(&d, Some(&log), op, value.to_string().as_bytes(), connect)
            .unwrap()
    };
    assert_eq!(published["bootstrap"]["report"]["loss"]["kind"], "unknown");
    assert_eq!(published["bootstrap"]["report"]["scope_id"], *tenant);
    input["step"] =
        json!({"kind":"transfer","acknowledgement":published["bootstrap"]["acknowledgement"]});
    let transferred = execute(&input);
    assert_eq!(transferred["bootstrap"]["epoch"], 2);
    assert_eq!(transferred, execute(&input));
    let mut renew = input.clone();
    renew["step"]["kind"] = json!("renew_pending");
    let configured = || {
        let mut d = reopen().with_ready(
            control_state::Source {
                target_file: dir.path().join("must-not-reread.json"),
                object: "state.json".into(),
                shared_key_file: None,
            },
            crate::server::tenant_provisioning::ready::Config::Successor,
        );
        d.pending_refresh = Some(control_state::PollThread::default());
        d.writer_renewals = Some((
            "66666666-7777-4888-8999-aaaaaaaaaaaa".into(),
            BTreeMap::from([(
                op.clone(),
                bootstrap_writer::Renewal::new(serde_json::from_value(renew.clone()).unwrap())
                    .unwrap(),
            )]),
        ));
        d
    };
    let renewal = |request: &Value| {
        bootstrap_writer::Renewal::new(serde_json::from_value(request.clone()).unwrap()).unwrap()
    };
    let d = configured();
    let mut readers = input.clone();
    readers["step"]["kind"] = json!("reader_plan");
    readers["step"]["reader"] = json!({
        "request_id":"abcdef01-2345-4678-8abc-0123456789ab",
        "identity":{
            "resource_id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
            "client_id":"11111111-2222-4333-8444-55555555abcd"
        },
        "environment_default_domain":"blue-1.westus2.azurecontainerapps.io",
        "min_replicas":1,"max_replicas":3,"capacity_bytes":1073741824
    });
    let plan = |request: &Value| {
        bootstrap_writer::execute(&d, None, op, request.to_string().as_bytes(), connect)
    };
    assert!(plan(&readers).is_err(), "no plan before the writer claims");
    let mut launch = input.clone();
    launch["step"]["kind"] = json!("writer_plan");
    let writer = plan(&launch).unwrap();
    let draft = &writer["bootstrap"];
    assert_eq!(
        writer_review,
        json!({
            "epoch":2, "deployable":false,
            "authority_revision":draft["authority_revision"],
            "approval_draft":draft["approval_draft"],
            "projection_sha256":draft["plan"]["projection_sha256"],
        })
    );
    let mut probe = launch.clone();
    probe["step"]["kind"] = json!("probe_writer");
    let mut publish = launch.clone();
    publish["step"]["kind"] = json!("publish_pending");
    assert_eq!(
        live_approval.0,
        serde_json::to_vec(&json!({
            "schema":"vlite.seed-successor-approval/2",
            "operation_id":op, "request_digest":intent.request_digest,
            "tenant_id":tenant, "approval":draft["approval_draft"], "controller_pending":true
        }))
        .unwrap()
    );
    for field in ["url", "controller", "body", "secret_projection", "approval"] {
        let mut supplied = probe.clone();
        supplied["step"][field] = json!("unexpected");
        assert_eq!(
            plan(&supplied).unwrap_err().code,
            "operation_request_invalid"
        );
    }
    let signer = dir.path().join(format!("tenant-validator-{tenant}.key"));
    let retained = dir.path().join("retained-signer");
    fs::rename(&signer, &retained).unwrap();
    assert_eq!(
        plan(&launch).unwrap_err().code,
        "validator_signer_custody_unproven"
    );
    assert!(!signer.exists());
    fs::rename(&retained, &signer).unwrap();
    assert_eq!(writer, plan(&launch).unwrap());
    assert_eq!(
        writer["bootstrap"]["receipt"],
        transferred["bootstrap"]["receipt"]
    );
    assert_eq!(writer["bootstrap"]["plan"]["deployable"], false);
    let mut review = launch.clone();
    review["step"]["kind"] = json!("approve_writer");
    review["step"]["controller_pending"] = json!(true);
    review["step"]["approval"] = writer["bootstrap"]["approval_draft"].clone();
    let approved = plan(&review).unwrap();
    assert_eq!(
        approved["bootstrap"]["stage"],
        "writer_configuration_approved"
    );
    assert_eq!(approved["bootstrap"]["deployable"], false);
    assert_eq!(plan(&review).unwrap(), approved);
    assert_eq!(
        d.ops
            .get(&d.ops.name(op, "successor-approval.json"))
            .unwrap()
            .unwrap(),
        live_approval
    );
    assert!(plan(&probe).is_err(), "no probe before the writer claims");
    let policy: crate::server::backup_policy::Policy =
        serde_json::from_value(input["policy"].clone()).unwrap();
    assert_eq!(
        writer["bootstrap"]["plan"]["projection_sha256"]["archive-policy.json"],
        sha256_hex(&serde_json::to_vec(&policy).unwrap())
    );
    let sets = connect(&policy.target).unwrap();
    let before = sets.read_authority().unwrap().unwrap().record;
    assert_eq!(before.scope_id, *tenant);
    assert_eq!(before.epoch, 2);
    assert!(before.writer_id.is_none() && before.head.is_none());
    assert_eq!(
        json!(before.base),
        published["bootstrap"]["report"]["archived"]
    );
    let (state, control_version) = d.objects.read().unwrap();
    assert!(reserved_create(&state, &intent));
    assert_eq!(
        state.writer_profile(tenant),
        Some(WriterProfile::DisposableV1)
    );
    let journal = d.ops.journal(op).unwrap();
    assert_eq!(journal.steps.len(), 3);
    assert_eq!(before.base.as_ref().unwrap().sequence, 0);
    let loaded = d.ops.load(op).unwrap();
    let profile = aca::Profile::resolve(&loaded).unwrap();
    let key = d
        .custody()
        .unwrap()
        .original(&d.ops, &loaded, &profile, None)
        .unwrap()
        .resolve(profile.seed_key_version().unwrap())
        .unwrap()
        .unwrap()
        .key;
    let (store, prefix) = sets.coordination();
    let guards = Guards::new(store, &prefix);
    let guard = guards.current().unwrap().unwrap();
    assert_eq!(guard.operation_id, *op);
    assert_eq!(guard.state, guard::State::WriteEnabled);
    let mut sizing = launch.clone();
    sizing["step"]["kind"] = json!("capacity_requirements");
    let sized = plan(&sizing).unwrap();
    let requirements = &sized["bootstrap"];
    assert_eq!(
        capacity_review,
        json!({
            "epoch":2, "qualified":false, "deployable":false,
            "authority_revision":requirements["authority_revision"],
            "approval_sha256":requirements["approval_sha256"],
            "emptydir_allowance_bytes":requirements["writer"]["emptydir_allowance_bytes"],
            "restore_floor_bytes":requirements["restore"]["floor_bytes"],
            "writer_floor_bytes":requirements["writer_floor_bytes"],
            "minimum_budget_bytes":requirements["minimum_budget_bytes"],
            "before_download":requirements["before_download"],
            "before_claim":requirements["before_claim"],
        })
    );
    let scratch = tempfile::tempdir().unwrap();
    let mut measure = sizing.clone();
    measure["step"]["kind"] = json!("measure_image");
    measure["step"]["work_dir"] = json!(scratch.path());
    measure["step"]["scratch_bytes"] = json!(128u64 << 20);
    let observation = sets.read_authority().unwrap().unwrap();
    let measured = plan(&measure).unwrap();
    let result = &measured["bootstrap"];
    assert_eq!(result["requirements"], sized["bootstrap"]);
    assert!(result.get("runtime_files").is_none());
    assert_eq!(result["qualified"], false);
    assert_eq!(result["deployable"], false);
    let sample = &result["exercise"];
    assert_eq!(sample["source"], "base");
    assert_eq!(sample["epoch"], 2);
    assert_eq!(sample["archive_epoch"], 1);
    assert_eq!(sample["sequence"], 0);
    assert_eq!(sample["writer_profile"], json!(WriterProfile::DisposableV1));
    assert_eq!(
        sample["manifest_sha256"],
        sized["bootstrap"]["base"]["manifest_sha256"]
    );
    assert_eq!(
        sample["archived_policy_sha256"],
        sized["bootstrap"]["archive_policy_sha256"]
    );
    assert_eq!(
        sample["spool_bytes"],
        sized["bootstrap"]["restore"]["database_bytes"]
    );
    for field in ["database_bytes", "segment_bytes", "bundle_bytes"] {
        assert_eq!(sample[field], sized["bootstrap"]["restore"][field]);
    }
    let restore = &sized["bootstrap"]["restore"];
    let candidate = capacity_trial(&measure, result);
    let trial = &live_measurement["bootstrap"];
    assert_eq!(trial["stage"], "capacity_measured");
    assert_eq!(trial["requirements"], sized["bootstrap"]);
    assert_eq!(trial["deployable"], false);
    assert_eq!(trial["qualified"], false);
    for image in [sample, &trial["exercise"]] {
        let phases = image["resource_samples"].as_array().unwrap();
        assert_eq!(phases.last().unwrap()["phase"], "retained_pair");
        assert!(phases.last().unwrap()["hwm_bytes"].as_u64().unwrap() > 0);
    }
    let capacity_bytes = regenerate_capacity(&candidate, trial);
    let decision = deployment_request(&candidate, trial);
    let reviewed = plan(&decision).unwrap();
    assert_eq!(
        d.ops
            .get(&d.ops.name(op, "successor-deployment-approval.json"))
            .unwrap()
            .unwrap(),
        live_deployment
    );
    assert_eq!(reviewed["bootstrap"]["stage"], "deployment_reviewed");
    assert_eq!(reviewed["bootstrap"]["qualified"], false);
    assert_eq!(reviewed["bootstrap"]["deployable"], false);
    let deliver = delivery_request(&decision, &reviewed);
    assert_eq!(
        plan(&deliver).unwrap_err().code,
        "encrypted_capacity_unqualified"
    );
    assert_eq!(
        sample["required_scratch_bytes"],
        restore["floor_bytes"].as_u64().unwrap() + restore["restored_bytes"].as_u64().unwrap()
    );
    assert!(
        sets.reader_pin_snapshot(&before.base.as_ref().unwrap().set_id)
            .unwrap()
            .is_empty()
    );
    assert_eq!(guards.current().unwrap().as_ref(), Some(&guard));
    assert_eq!(sample["samples"][2]["files"], 3);
    for (i, count) in [2, 3, 4].into_iter().enumerate() {
        assert_eq!(sample["samples"][i]["scratch_used_inodes"], count);
    }
    assert_eq!(sets.read_authority().unwrap().unwrap(), observation);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(d.objects.read().unwrap().1, control_version);
    assert_eq!(plan(&sizing).unwrap(), sized);
    assert_eq!(fs::read_dir(scratch.path()).unwrap().count(), 0);
    let target = policy.target.clone();
    let reopened = connect(&target).unwrap();
    let archive = archive_target::writer(&d.ops, &loaded, &profile).unwrap();
    let bound = runtime::bind(&d.ops, op, &archive.writer_identities[0]).unwrap();
    assert_eq!(
        plan(&publish).unwrap_err().code,
        "successor_approval_mismatch"
    );
    drop(d);
    let approved_controller = || {
        let mut d = configured();
        d.writer_initializations.insert(
            op.clone(),
            sized["bootstrap"]["approval_sha256"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
        Arc::new(d)
    };
    // A static initialization grant cannot initialize again on restart.
    {
        let d = approved_controller();
        let log = audit::Log::open(dir.path()).unwrap();
        d.refresh_next_with(
            &mut String::new(),
            |_, _| panic!("no legacy refresh"),
            |d, op, renewal| bootstrap_writer::refresh(d, Some(&log), op, renewal, connect),
        )
        .unwrap();
        let event = log.tail(1).unwrap().pop().unwrap();
        assert_eq!(event["actor"], "worker:writer-renewal");
        assert_eq!(event["action"], "bootstrap-writer-renew-pending");
        assert_eq!(event["operation_id"], *op);
        assert_eq!(event.as_object().unwrap().len(), 5);
        assert_eq!(
            d.ops
                .get(&d.ops.name(op, "successor-pending-initialization.json"))
                .unwrap()
                .unwrap(),
            spent
        );
    }
    // Resume using only the original private decisions, including after claim.
    let mut watched = configured();
    watched.writer_renewals = None;
    let d = Arc::new(with_pending_watch(watched));
    let log = Arc::new(audit::Log::open(dir.path()).unwrap());
    let plan = |request: &Value| {
        bootstrap_writer::execute(&d, None, op, request.to_string().as_bytes(), connect)
    };
    let refreshed = plan(&renew).unwrap();
    assert_eq!(
        refreshed["bootstrap"]["witness_revision"],
        live_revision + 2
    );
    assert_eq!(refreshed["bootstrap"]["generation"], state.generation());
    assert_eq!(refreshed["bootstrap"]["activated"], false);
    assert_eq!(refreshed["bootstrap"]["deployable"], false);
    assert_eq!(d.objects.read().unwrap().1, control_version);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(reopened.read_authority().unwrap().unwrap(), observation);
    let custody = d.custody().unwrap();
    let capacity =
        crate::server::writer_authority::image::capacity::CapacityFile::parse(&capacity_bytes)
            .unwrap();
    let files = runtime::successor::materialize(
        &bound,
        &policy,
        &custody.recorded_files(&d.ops, &bound).unwrap(),
        &writer["bootstrap"]["plan"],
        &capacity,
    )
    .unwrap();
    let control = files
        .iter()
        .find(|f| f.filename == "control-target.json")
        .unwrap();
    let (projections, root) = connect(&serde_json::from_slice(&control.bytes).unwrap())
        .unwrap()
        .coordination();
    let name = format!("{root}{}", runtime::CONTROL_OBJECT);
    assert!(!projections.get(&name, 65_536).unwrap().etag.is_empty());
    // The configured renewal runs through the pending scheduler: only the
    // exact request, over the original reserved disposable slot.
    let etag = || projections.get(&name, 65_536).unwrap().etag;
    let renew_now = || {
        d.refresh_next_with(
            &mut String::new(),
            |_, _| panic!("no legacy refresh"),
            |d, op, renewal| bootstrap_writer::refresh(d, Some(&log), op, renewal, connect),
        )
    };
    let renewed = etag();
    renew_now().unwrap();
    assert_ne!(etag(), renewed);
    assert_eq!(
        d.ops
            .get(&d.ops.name(op, "successor-pending-initialization.json"))
            .unwrap()
            .unwrap(),
        spent
    );
    let mut stale = Vec::new();
    for (field, value) in [
        ("expected_lifecycle_generation", json!(2)),
        ("validator", json!("aaaaaaaaaaaa")),
        ("request_digest", json!("0".repeat(64))),
    ] {
        let mut request = renew.clone();
        request[field] = value;
        stale.push(request);
    }
    let mut request = renew.clone();
    request["step"]["acknowledgement"]["expected_revision"] = json!("0".repeat(32));
    stale.push(request);
    let mut request = renew.clone();
    request["policy"]["target"]["prefix"] = json!("elsewhere/");
    stale.push(request);
    let unchanged = etag();
    for request in &stale {
        assert!(bootstrap_writer::renew(&d, None, op, &renewal(request), connect).is_err());
        assert_eq!(etag(), unchanged);
    }
    assert_eq!(
        plan(&renew).unwrap()["bootstrap"]["witness_revision"],
        live_revision + 4
    );
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(d.objects.read().unwrap().1, control_version);
    let desired = &writer["bootstrap"]["plan"];
    let dispatch_name = d.ops.name(op, "successor-delivery.json");
    assert!(d.ops.get(&dispatch_name).unwrap().is_none());
    let admin_dir = d.locked_admin.as_ref().unwrap().0.clone();
    let decision = |kind: &str| admin_dir.join(format!("tenant-{kind}-{op}.json"));
    let review_only: Value =
        serde_json::from_slice(&fs::read(decision("deployment")).unwrap()).unwrap();
    let mut launch = review_only.clone();
    launch["schema"] = json!("vlite.local-writer-deployment/2");
    launch["launch"] = json!(image::capacity::PENDING_PROFILE);
    let config_digest = sha256_hex(&fs::read(decision("configuration")).unwrap());
    let capacity_watch = || bootstrap_writer::capacity_watch::Watch::new(config_digest.clone());
    let poll_over = |watch: &mut bootstrap_writer::capacity_watch::Watch,
                     simulated: &worker::Simulated,
                     controller: &str,
                     upgrade: bool,
                     during_read: &dyn Fn()| {
        let mut tick = || {
            watch.poll_over(
                &d,
                Some(&log),
                op,
                worker::Environment {
                    admin_dir: &admin_dir,
                    controller,
                    simulated: Some((simulated, during_read)),
                },
                connect,
            )
        };
        assert!(!tick()?);
        if upgrade {
            install_decision(&admin_dir, op, "deployment", &review_only);
            assert!(!tick()?);
            assert!(!tick()?);
            assert!(d.ops.get(&dispatch_name).unwrap().is_none());
            install_decision(&admin_dir, op, "deployment", &launch);
        }
        tick()
    };
    let execute_over =
        |simulated: &worker::Simulated, controller: &str, upgrade: bool, during_read: &dyn Fn()| {
            poll_over(
                &mut capacity_watch(),
                simulated,
                controller,
                upgrade,
                during_read,
            )
        };
    let execute = |simulated: &worker::Simulated, controller: &str, upgrade: bool| {
        execute_over(simulated, controller, upgrade, &|| {})
    };
    // The same deployment review cannot dispatch until the exact v2 launch
    // decision and a current private Pending grant are both present.
    let workload = &archive.writer_identities[0].resource_id;
    arm::refuse_successor_attempt(Some("rg-1"), workload, |simulated, controller| {
        assert!(!execute(simulated, controller, false).unwrap());
        assert!(d.ops.get(&dispatch_name).unwrap().is_none());
        let mut wrong = launch.clone();
        wrong["launch"] = json!("active");
        install_decision(&admin_dir, op, "deployment", &wrong);
        assert_eq!(
            execute(simulated, controller, false).unwrap_err().code,
            "local_writer_deployment_invalid"
        );
        install_decision(&admin_dir, op, "deployment", &launch);
        fs::rename(decision("pending"), decision("saved")).unwrap();
        assert_eq!(
            execute(simulated, controller, false).unwrap_err().code,
            "local_writer_pending_invalid"
        );
        fs::rename(decision("saved"), decision("pending")).unwrap();
    });
    // The production binding refuses before any writer request or
    // delivery intent: without isolation evidence nothing is bound, and
    // evidence of another resource group does not hold the writer.
    let other = format!("{workload}-other");
    for (group, identity, code) in [
        (None, workload, "create_primitive_unproven"),
        (Some("rg-2"), workload, "isolation_unproven"),
        (Some("rg-1"), &other, "isolation_unproven"),
        (Some("rg-1"), workload, "qualification_missing"),
    ] {
        renew_now().unwrap();
        crate::server::tenant_provisioning::arm::refuse_successor_attempt(
            group,
            identity,
            |simulated, controller| {
                assert_eq!(
                    execute(simulated, controller, false).unwrap_err().code,
                    code
                );
            },
        );
        assert!(d.ops.get(&dispatch_name).unwrap().is_none());
    }
    let mut pending_watch = None;
    let mut attempt = |found: Option<&Value>| {
        renew_now().unwrap();
        let lose_reply = deployment == dedicated::DEPLOYMENT && found.is_none();
        crate::server::tenant_provisioning::arm::record_successor_attempt(
            &intent,
            desired,
            &archive.writer_identities[0],
            found,
            lose_reply,
            |simulated, controller| {
                let before = etag();
                let mut watch = capacity_watch();
                let result = poll_over(&mut watch, simulated, controller, found.is_none(), &|| {
                    let event = log.tail(1).unwrap().pop().unwrap();
                    assert_eq!(event["action"], "bootstrap-writer-deliver");
                    assert_eq!(
                        event["decision_sha256"],
                        sha256_hex(&fs::read(decision("deployment")).unwrap())
                    );
                    renew_now().unwrap();
                });
                if lose_reply {
                    assert_eq!(result.unwrap_err().code, "writer_key_delivery_unconfirmed");
                    // Keep the same refused capacity watcher and the consumed
                    // delivery intent. Only authenticated observation may follow.
                    pending_watch =
                        Some(bootstrap_writer::PublicationWatch::with_capacity(op, watch));
                } else {
                    assert!(result.unwrap());
                }
                assert_ne!(etag(), before);
            },
        )
    };
    let preflight = admin_dir.join(aca::preflight_evidence::RECORD);
    fs::create_dir_all(preflight.parent().unwrap()).unwrap();
    let mut qualified = compute_record(desired);
    qualified["qualification"]["pending_writer_binary_sha256"] = json!("0".repeat(64));
    fs::write(&preflight, qualified.to_string()).unwrap();
    renew_now().unwrap();
    arm::refuse_successor_attempt(Some("rg-1"), workload, |simulated, controller| {
        assert_eq!(
            execute(simulated, controller, false).unwrap_err().code,
            "qualification_missing"
        );
    });
    assert!(d.ops.get(&dispatch_name).unwrap().is_none());
    qualified["qualification"]["pending_writer_binary_sha256"] =
        json!(capacity.platform.binary_sha256);
    fs::write(&preflight, qualified.to_string()).unwrap();
    // Live isolation must not hold the seed lock or pin the old Pending
    // observation. Recheck both the preflight bytes and private consent.
    arm::refuse_successor_attempt(Some("rg-1"), workload, |simulated, controller| {
        let before = etag();
        let result = execute_over(simulated, controller, false, &|| {
            renew_now().unwrap();
            fs::write(&preflight, format!("{qualified}\n")).unwrap();
        });
        assert_ne!(etag(), before);
        assert_eq!(result.unwrap_err().code, "qualification_missing");
        fs::write(&preflight, qualified.to_string()).unwrap();
        let result = execute_over(simulated, controller, false, &|| {
            fs::rename(decision("deployment"), decision("saved")).unwrap();
        });
        assert_eq!(result.unwrap_err().code, "local_writer_deployment_invalid");
        fs::rename(decision("saved"), decision("deployment")).unwrap();
    });
    assert!(d.ops.get(&dispatch_name).unwrap().is_none());
    let scratch = live_scratch.path();
    let saved_scratch = tempfile::tempdir().unwrap();
    let original_scratch = saved_scratch.path().join("original");
    fs::rename(scratch, &original_scratch).unwrap();
    std::os::unix::fs::symlink(&admin_dir, scratch).unwrap();
    renew_now().unwrap();
    arm::refuse_successor_attempt(Some("rg-1"), workload, |simulated, controller| {
        assert_eq!(
            execute(simulated, controller, false).unwrap_err().code,
            "local_writer_capacity_invalid"
        );
    });
    assert!(d.ops.get(&dispatch_name).unwrap().is_none());
    fs::remove_file(scratch).unwrap();
    fs::rename(original_scratch, scratch).unwrap();
    let sent = attempt(None).unwrap();
    assert_eq!(fs::read_dir(live_scratch.path()).unwrap().count(), 0);
    live_scratch.close().unwrap();
    fs::remove_file(preflight).unwrap();
    let delivery_intent = d.ops.get(&dispatch_name).unwrap().unwrap();
    if deployment != dedicated::DEPLOYMENT {
        let found = successor_app(&intent, desired);
        assert!(attempt(Some(&found)).is_none());
    }
    assert_eq!(d.ops.get(&dispatch_name).unwrap().unwrap(), delivery_intent);
    assert!(
        sent["properties"]["template"]
            .get("initContainers")
            .is_none()
    );
    let secrets = sent["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap();
    assert_eq!(secrets.len(), 8);
    let original = custody.original(&d.ops, &loaded, &profile, None).unwrap();
    let encryption = secrets[0]["value"].as_str().unwrap();
    let token = secrets[1]["value"].as_str().unwrap();
    assert!(original.writer_binding()["projected_sha256"] == sha256_hex(encryption.as_bytes()));
    assert!(is_hex(token, 64) && token != encryption);
    let stored = std::str::from_utf8(&delivery_intent.0).unwrap();
    assert!(!stored.contains(encryption) && !stored.contains(token));
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(d.objects.read().unwrap().1, control_version);
    renew_now().unwrap();
    if ordinary {
        use crate::server::{
            principal_envelope::HEADER,
            reader_staleness::{CHALLENGE, OBSERVATION},
            tenant_provisioning::{reader_inputs, validator_bound},
        };
        delivery::installer_process::with_successor(&sent, |base, docker| {
            let serving = reopened.read_authority().unwrap().unwrap().record;
            assert!(serving.writer_id.is_some());
            let head = serving.head.as_ref().unwrap();
            assert_eq!((serving.epoch, head.epoch, head.sequence), (2, 2, 0));
            assert_eq!(serving.base, before.base);
            let client = reqwest::blocking::Client::builder()
                .no_proxy()
                .timeout(std::time::Duration::from_secs(5))
                .build()
                .unwrap();
            let ready = client
                .get(format!("{base}/ready"))
                .send()
                .unwrap()
                .error_for_status()
                .unwrap();
            let body: Value = serde_json::from_slice(&ready.bytes().unwrap()).unwrap();
            assert_eq!(body["admission"], "pending");
            assert_eq!(body["operation_id"], *op);
            assert_eq!(
                body["secret_projection"]["files"].as_array().unwrap().len(),
                6
            );
            let validator = d.ops.delivered(op).unwrap().credential_id;
            let lineage = u64::from_str_radix(&serving.lineage, 16).unwrap();
            let grant =
                validator_bound(&d.ops, &state, &intent, &validator, lineage, now()).unwrap();
            let signer = custody.recorded_validator(&d.ops, tenant).unwrap().signer;
            let sign = || {
                signer
                    .signer
                    .sign(&signer.claims(
                        &grant,
                        &runtime::audience(tenant),
                        state.generation(),
                        now(),
                    ))
                    .unwrap()
            };
            let url = format!("{base}/v1/collections");
            assert_eq!(
                client.get(&url).bearer_auth(token).send().unwrap().status(),
                StatusCode::UNAUTHORIZED
            );
            assert_eq!(
                client
                    .get(&url)
                    .header(HEADER, sign())
                    .send()
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
            assert_eq!(
                client
                    .post(&url)
                    .header(HEADER, sign())
                    .header("content-type", "application/json")
                    .body(r#"{"name":"forbidden","dimensions":3}"#)
                    .send()
                    .unwrap()
                    .status(),
                StatusCode::FORBIDDEN
            );
            let settings: reader_inputs::FirstReader =
                serde_json::from_value(readers["step"]["reader"].clone()).unwrap();
            let keys = files
                .iter()
                .find(|f| f.filename == "public-keys.json")
                .unwrap();
            let spec = settings
                .spec(
                    &d.ops,
                    &loaded,
                    &profile,
                    &d.ops.binding(op).unwrap().unwrap().target,
                    serde_json::from_slice(&keys.bytes).unwrap(),
                )
                .unwrap();
            docker.with_strict_reader(&spec, &reopened, &before, encryption, |reader, slot| {
                assert_ne!(reader, base);
                let ready = client
                    .get(format!("{reader}/ready"))
                    .send()
                    .unwrap()
                    .error_for_status()
                    .unwrap();
                let status: Value = serde_json::from_slice(&ready.bytes().unwrap()).unwrap();
                assert_eq!(status["admission"], "pending");
                assert_eq!(status["operation_id"], *op);
                assert_eq!(
                    status["secret_projection"]["files"]
                        .as_array()
                        .unwrap()
                        .len(),
                    5
                );
                let reply = client
                    .get(format!("{reader}/v1/collections"))
                    .header(HEADER, sign())
                    .header(CHALLENGE, "a".repeat(64))
                    .send()
                    .unwrap();
                assert_eq!(reply.status(), StatusCode::OK);
                assert!(reply.headers().contains_key(OBSERVATION));
                assert_eq!(reply.headers()["x-vlite-epoch"], "2");
                assert_eq!(reply.headers()["x-vlite-applied-sequence"], "0");
                let pins = reopened.reader_pin_snapshot(&head.set_id).unwrap();
                assert_eq!(pins.len(), 1);
                assert_eq!(
                    pins[0].pin.reason,
                    crate::server::reader_apply::pin_reason("strict-reader")
                );
                assert!(crate::Database::open_read_only(slot).is_err());
                let copy = crate::Database::open_read_only_encrypted(slot, &key).unwrap();
                assert_eq!(copy.lineage(), Some(lineage));
                assert_eq!(copy.sequence, head.sequence);
                assert_eq!(
                    client.get(format!("{base}/ready")).send().unwrap().status(),
                    StatusCode::OK
                );
            });
            assert_eq!(reopened.read_authority().unwrap().unwrap().record, serving);
            assert!(reserved_create(&d.objects.read().unwrap().0, &intent));
        });
        return;
    }
    let mut advanced = None;
    // The REST reader submission, its approval and both strict followers
    // run while the transferred writer, its archive runtime and router live.
    crate::server::writer_authority::exercise_transferred_writer(
        sets,
        policy,
        key.clone(),
        |mount| {
            assert_eq!(reopened.read_authority().unwrap().unwrap(), observation);
            assert_eq!(fs::read_dir(mount).unwrap().count(), 0);
            for (index, file) in files.iter().enumerate() {
                let entry = &trial["runtime_files"][index];
                assert_eq!(entry["path"], file.filename);
                assert_eq!(entry["secretRef"], file.secret_name);
                assert_eq!(entry["bytes"], file.bytes.len());
                assert_eq!(entry["sha256"], sha256_hex(&file.bytes));
                let delivered = &secrets[index + 2];
                assert_eq!(delivered["name"], file.secret_name);
                let bytes = delivered["value"].as_str().unwrap().as_bytes();
                assert!(bytes == file.bytes);
                fs::write(mount.join(file.filename), bytes).unwrap();
            }
            let projection = SecretProjection::for_test(
                deployment,
                &aca::bound_app_name(op, "writer").unwrap(),
                "writer",
                "1",
                mount,
            )
            .unwrap()
            .plan_writer_image_capacity(true)
            .unwrap();
            assert_eq!(
                projection.report().unwrap(),
                trial["expected_writer_projection"]
            );
            Some(projection)
        },
        || {
            // Claim and first baseline are separate operations. The Pending
            // worker can run between them without losing the live grant.
            let before = etag();
            assert_eq!(renew_now().unwrap_err().code, "pending_writer_transition");
            assert_eq!(etag(), before);
        },
        |ready, service, mount, put, snapshot| {
            let serving = reopened.read_authority().unwrap().unwrap();
            assert_eq!(serving.record.epoch, 2);
            assert_eq!(serving.record.base, before.base);
            assert_eq!(serving.record.head.as_ref().unwrap().sequence, 1);
            if deployment == dedicated::DEPLOYMENT {
                assert!(
                    check_successor_https(
                        &d,
                        &intent,
                        &probe,
                        &writer["bootstrap"]["plan"],
                        service,
                        mount,
                        connect,
                        pending_watch.take(),
                        || panic!("approval must be explicit"),
                        |_, _| panic!("must not activate"),
                    )
                    .is_none()
                );
                assert_eq!(d.ops.get(&dispatch_name).unwrap().unwrap(), delivery_intent);
                advanced = Some(serving.record);
                return;
            }
            assert!(plan(&launch).is_err(), "no second launch after a claim");
            let decision = seed::custody::first_writer::LocalTransfer::read(&custody, op)
                .unwrap()
                .unwrap();
            let request = Request {
                intent: &intent,
                generation: input["expected_lifecycle_generation"].as_u64().unwrap(),
                validator: input["validator"].as_str().unwrap(),
                policy: &Admitted {
                    revision: None,
                    policy: serde_json::from_value(input["policy"].clone()).unwrap(),
                },
                local_publication: None,
                local_pending: None,
                local_capacity: None,
            };
            assert!(
                request
                    .execute(
                        &d,
                        &seed::custody::first_writer::BootstrapStep::ReviewWriterPaired(decision),
                        None,
                        connect,
                        || panic!("review cannot probe"),
                        None,
                    )
                    .is_err(),
                "no preclaim writer review after a claim"
            );
            assert!(plan(&review).is_err(), "no stale review after a claim");
            assert!(plan(&deliver).is_err(), "no second create after a claim");
            assert!(plan(&sizing).is_err(), "no preclaim sizing after a claim");
            assert!(plan(&candidate).is_err(), "no capacity trial after a claim");
            assert!(
                plan(&measure).is_err(),
                "no measurement of a different epoch or head"
            );
            assert!(serving.record.writer_id.is_some());
            assert!(
                bootstrap_writer::execute(&d, None, op, input.to_string().as_bytes(), connect)
                    .is_err()
            );
            assert_eq!(reopened.read_authority().unwrap().unwrap(), serving);
            assert_eq!(guards.current().unwrap().as_ref(), Some(&guard));
            assert_eq!(d.ops.journal(op).unwrap(), journal);
            assert_eq!(
                d.ops.delivered(op).unwrap().credential_id,
                input["validator"]
            );
            assert_eq!(d.objects.read().unwrap().1, control_version);
            assert!(!seed::custody::delivery::recorded(&d.ops, op).unwrap());
            assert!(d.ops.terminal(op).unwrap().is_none());
            let planned = plan(&readers).unwrap();
            let witness = &ready["secret_projection"];
            assert_eq!(witness["files"].as_array().unwrap().len(), 6);
            assert_eq!(trial["expected_writer_projection"], *witness);
            assert_eq!(planned["bootstrap"]["expected_writer_projection"], *witness);
            // The actual pending worker renews the Serving writer's
            // admission, then stops before the manual successor checks.
            let after_claim = etag();
            renew_now().unwrap();
            assert_ne!(etag(), after_claim, "claim must not disable renewal");
            let serving_etag = etag();
            let admin = dir.path().to_owned();
            let refresh_log = log.clone();
            d.start_pending_over(
                |_, _| panic!("no legacy refresh"),
                move |d, op, renewal| {
                    bootstrap_writer::refresh(d, Some(&refresh_log), op, renewal, local_sets)
                },
                move || model_overlay(&admin),
            )
            .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while etag() == serving_etag {
                assert!(std::time::Instant::now() < deadline, "no scheduled renewal");
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            d.stop_pending();
            let stopped = etag();
            std::thread::sleep(std::time::Duration::from_millis(1_500));
            assert_eq!(etag(), stopped);
            assert_eq!(d.ops.journal(op).unwrap(), journal);
            assert_eq!(reopened.read_authority().unwrap().unwrap(), serving);
            let (objects, prefix) = reopened.coordination();
            let claim = image::decode_claim_receipt(
                &objects
                    .get(
                        &image::coordination_name(&prefix, 2, image::CLAIM_FILE),
                        65_536,
                    )
                    .unwrap()
                    .bytes,
            )
            .unwrap();
            let members = Membership::open(&*objects, &prefix, 2).unwrap();
            let request = members.claim_name(&claim.attempt.nonce);
            let saved_request = objects.get(&request, 65_536).unwrap().bytes;
            objects.delete(&request).unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "seed_successor_capacity_unproven"
            );
            objects.put(&request, &saved_request, Cond::Create).unwrap();
            let capacity = members.capacity_name(&claim.attempt.nonce);
            let saved_capacity = objects.get(&capacity, 65_536).unwrap().bytes;
            objects.delete(&capacity).unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "seed_successor_capacity_unproven"
            );
            let mut invalid: Value = serde_json::from_slice(&saved_capacity).unwrap();
            invalid["sample"]["used"] = json!(u64::MAX);
            let version = objects
                .put(
                    &capacity,
                    &serde_json::to_vec(&invalid).unwrap(),
                    Cond::Create,
                )
                .unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "seed_successor_capacity_unproven"
            );
            let mut late: Value = serde_json::from_slice(&saved_capacity).unwrap();
            late["sampled_unix_ms"] = json!(claim.claimed_unix_ms + 1);
            let version = objects
                .put(
                    &capacity,
                    &serde_json::to_vec(&late).unwrap(),
                    Cond::Match(&version),
                )
                .unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "seed_successor_capacity_unproven"
            );
            objects
                .put(&capacity, &saved_capacity, Cond::Match(&version))
                .unwrap();
            assert_eq!(plan(&readers).unwrap(), planned);
            // Keep the entire membership chain consistent. Neither a
            // successful zero-peak sample nor a matching file digest proves
            // that this budget could restore the approved base on this app.
            let member_name = members.member_name(1);
            let head_name = members.head_name();
            let member = objects.get(&member_name, 65_536).unwrap().bytes;
            let head = objects.get(&head_name, 65_536).unwrap().bytes;
            let replace = |name: &str, bytes: &[u8]| {
                let etag = objects.get(name, 65_536).unwrap().etag;
                objects.put(name, bytes, Cond::Match(&etag)).unwrap();
            };
            let (original, _) = members.lookup(&claim.attempt.nonce).unwrap();
            let (record, file) = members.capacity_with_file(&original).unwrap().unwrap();
            assert_eq!(file.bytes(), capacity_bytes);
            // A valid restore and a non-negative balance do not prove room
            // for the required first baseline on this post-restore volume.
            let peak = &sized["bootstrap"]["first_publication"];
            let write = &sized["bootstrap"]["first_write"];
            let claim_peak = &sized["bootstrap"]["before_claim"];
            let baseline = peak["additional_bytes"].as_u64().unwrap() + record.sample.free_reserve;
            let bytes =
                claim_peak["additional_bytes"].as_u64().unwrap() + record.sample.free_reserve;
            assert!(bytes > baseline);
            let inodes = claim_peak["additional_inodes"].as_u64().unwrap();
            for (available, free_inodes, fits) in [
                (baseline, inodes, false),
                (bytes - 1, inodes, false),
                (bytes, inodes - 1, false),
                (bytes, inodes, true),
            ] {
                let mut edge = record.clone();
                edge.sample.available_bytes = available;
                edge.sample.available_inodes = free_inodes;
                replace(&capacity, &serde_json::to_vec(&edge).unwrap());
                assert_eq!(
                    plan(&readers).err().map(|e| e.code),
                    (!fits).then_some("seed_successor_capacity_unproven"),
                    "{available} bytes, {free_inodes} inodes"
                );
            }
            replace(&capacity, &saved_capacity);
            let allowance = sized["bootstrap"]["writer"]["emptydir_allowance_bytes"]
                .as_u64()
                .unwrap();
            let floor = restore["floor_bytes"].as_u64().unwrap();
            let used = record.sample.used;
            let minimum = write["floor_bytes"].as_u64().unwrap() + file.overhead_bytes;
            let claim_budget = used
                + record.sample.reserved
                + claim_peak["additional_bytes"].as_u64().unwrap()
                + file.overhead_bytes;
            assert!(claim_budget >= minimum && minimum > floor + file.overhead_bytes);
            // A fresh restart also needs the grown database, its retained
            // baseline and its replacement spool, with the same write budget.
            let budget = claim_budget.max(
                minimum
                    + 3 * write["growth_bytes"].as_u64().unwrap()
                    + sized["bootstrap"]["restart_metadata_bytes"]
                        .as_u64()
                        .unwrap(),
            );
            for (field, value, reserve, measured, fits) in [
                ("/restore_envelope/max_bundle_bytes", 0, 0, used, false),
                ("/budget_bytes", allowance + 1, 0, used, false),
                ("/budget_bytes", floor, 0, used, false),
                ("/budget_bytes", budget - 1, 0, used, false),
                ("/budget_bytes", budget, 0, used, true),
                // A low physical sample cannot waive the logical image floor.
                ("/budget_bytes", minimum - 1, 0, 0, false),
                ("/budget_bytes", allowance - 1, 1, used, true),
                ("/budget_bytes", allowance, 1, used, false),
                ("/budget_bytes", allowance, u64::MAX, used, false),
            ] {
                let mut document: Value = serde_json::from_slice(file.bytes()).unwrap();
                *document.pointer_mut(field).unwrap() = json!(value);
                document["free_reserve_bytes"] = json!(reserve);
                let bytes = serde_json::to_vec(&document).unwrap();
                let changed = image::capacity::CapacityFile::parse(&bytes).unwrap();
                let mut linked = original.clone();
                linked.context.measurement = Some(changed.measurement());
                let linked = serde_json::to_vec(&linked).unwrap();
                let mut tip: Value = serde_json::from_slice(&head).unwrap();
                tip["tip"] = json!(sha256_hex(&linked));
                let mut evidence = record.clone();
                evidence.capacity_file = base64::prelude::BASE64_STANDARD.encode(bytes);
                evidence.sample.budget = changed.budget_bytes;
                evidence.sample.used = measured;
                evidence.sample.free_reserve = reserve;
                // Node-wide free space must not mask the smaller ACA allowance.
                evidence.sample.available_bytes = u64::MAX;
                evidence.sample.measurement = Some(changed.measurement());
                evidence.capacity_file_sha256 = changed.file_sha256;
                replace(&member_name, &linked);
                replace(&head_name, &serde_json::to_vec(&tip).unwrap());
                replace(&capacity, &serde_json::to_vec(&evidence).unwrap());
                let (current, _) = members.lookup(&claim.attempt.nonce).unwrap();
                assert_eq!(members.capacity(&current).unwrap().unwrap(), evidence);
                assert_eq!(
                    plan(&readers).err().map(|e| e.code),
                    Some(if fits {
                        "successor_deployment_mismatch"
                    } else {
                        "seed_successor_capacity_unproven"
                    }),
                    "{field}={value}, reserve={reserve}, used={measured}"
                );
            }
            replace(&member_name, &member);
            replace(&head_name, &head);
            replace(&capacity, &saved_capacity);
            assert_eq!(plan(&readers).unwrap(), planned);
            let current = serving.record.head.as_ref().unwrap();
            let copy = tempfile::tempdir().unwrap();
            let (measured, trial_file) = crate::server::writer_authority::measure_encrypted_image(
                &reopened,
                &serving,
                &key,
                copy.path(),
                128 << 20,
                || Ok(now()),
                None,
            )
            .unwrap();
            assert!(trial_file.is_none());
            let exact = measured["restored_bytes"].as_u64().unwrap();
            assert!(exact > measured["database_bytes"].as_u64().unwrap());
            let mut small = readers.clone();
            small["step"]["reader"]["capacity_bytes"] = json!(exact - 1);
            assert_eq!(plan(&small).unwrap_err().code, "reader_capacity_exceeded");
            small["step"]["reader"]["capacity_bytes"] = json!(exact);
            small["step"]["reader"]["request_id"] = json!("abcdef01-2345-4678-8abc-0123456789ad");
            let exact_plan = plan(&small).expect("checkpoint envelopes are not follower bytes");
            assert_eq!(plan(&readers).unwrap(), planned);
            // Admit exactly the four direct writes and the two gateway
            // commits. The next direct write must still outgrow the plan.
            let frame = exact - measured["database_bytes"].as_u64().unwrap();
            let size = copy.path().join("probe-size.vlite");
            let mut sample = crate::Database::create_with_options(
                &size,
                3,
                crate::CreateOptions {
                    encryption: Some(crate::EncryptionKey::from_bytes([9; 32])),
                    ..Default::default()
                },
            )
            .unwrap();
            let start = fs::metadata(&size).unwrap().len();
            let name = format!("t{tenant}__probe");
            sample
                .create_collection(
                    &name,
                    crate::CollectionSpec {
                        dimensions: 2,
                        settings: Default::default(),
                    },
                )
                .unwrap();
            sample
                .collection_mut(&name)
                .unwrap()
                .put(1, &[1.0, 0.0], &[])
                .unwrap();
            sample.close().unwrap();
            let gateway_bytes = fs::metadata(&size).unwrap().len() - start;
            readers["step"]["reader"]["capacity_bytes"] = json!(exact + 3 * frame + gateway_bytes);
            let planned = plan(&readers).unwrap();
            assert_eq!(reopened.read_authority().unwrap().unwrap(), serving);
            assert!(
                reopened
                    .reader_pin_snapshot(&current.set_id)
                    .unwrap()
                    .is_empty()
            );
            fs::rename(&signer, &retained).unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "validator_signer_custody_unproven"
            );
            assert!(!signer.exists());
            fs::rename(&retained, &signer).unwrap();
            assert_eq!(planned, plan(&readers).unwrap());
            let prepared = &planned["bootstrap"];
            assert_eq!(prepared["stage"], "reader_plan");
            let reader_op = prepared["reader_operation_id"].as_str().unwrap();
            assert!(d.ops.read_intent(reader_op).unwrap().is_none());
            assert!(
                !dir.path()
                    .join(format!("tenant-reader-token-{tenant}.key"))
                    .exists()
            );
            assert_eq!(d.ops.journal(op).unwrap(), journal);
            let mut wrong = readers.clone();
            wrong["step"]["reader"]["identity"]["client_id"] = json!(target.client_id);
            assert!(plan(&wrong).is_err());
            let mut stale = readers.clone();
            stale["step"]["acknowledgement"]["expected_epoch"] = json!("2");
            assert!(plan(&stale).is_err());
            let admin = dir.path().to_owned();
            rest.app = crate::server::configured_routes(
                rest.service.clone().with_tenant_deployments(d.clone()),
            );
            let rt = tokio::runtime::Builder::new_current_thread()
                .on_thread_start(move || model_overlay(&admin))
                .enable_all()
                .build()
                .unwrap();
            let approval_path =
                format!("/v1/admin/tenant-deployment-operations/{op}/approve-readers");
            let approve =
                |body: &Value| rt.block_on(rest.call("POST", &approval_path, Some(body.clone())));
            let approval = json!({
                "reader":readers["step"]["reader"],
                "reader_operation_id":reader_op,
                "writer_projection_sha256":prepared["expected_writer_projection"]["projection_sha256"],
                "approval_draft":prepared["approval_draft"],
            });
            assert_eq!(approve(&approval).0, StatusCode::NOT_FOUND);
            assert!(d.ops.read_intent(reader_op).unwrap().is_none());
            let (status, accepted) = rt.block_on(rest.call(
                "POST",
                &format!("/v1/admin/tenant-deployments/{tenant}/readers"),
                Some(prepared["submission"].clone()),
            ));
            assert_eq!(status, StatusCode::ACCEPTED);
            assert_eq!(accepted["operation"]["operation_id"], reader_op);
            assert_eq!(plan(&readers).unwrap(), planned);
            let mut changed = readers.clone();
            changed["step"]["reader"]["max_replicas"] = json!(2);
            assert_eq!(
                plan(&changed).unwrap_err().code,
                "operation_request_conflict"
            );
            let loaded = d.ops.load(reader_op).unwrap();
            let dispatch = || {
                let stored = archive_target::for_reader(&d.ops, &loaded.intent)?;
                let class = reader_inputs::classify(&d.objects.read()?.0, tenant);
                reader_inputs::dispatch(class, &loaded, &stored, Some(&reopened), Some(0))
            };
            assert_eq!(
                dispatch().err().unwrap().code,
                "reader_approval_unavailable"
            );
            let pending = dir.path().join(format!("tenant-pending-{op}.json"));
            let paused = pending.with_extension("paused");
            fs::rename(&pending, &paused).unwrap();
            assert_eq!(approve(&approval).1["error"]["code"], "reader_plan_unbound");
            fs::rename(&paused, &pending).unwrap();
            assert_eq!(
                bootstrap_writer::approve_readers(
                    &d,
                    op,
                    "other",
                    serde_json::from_value(approval.clone()).unwrap()
                )
                .unwrap_err()
                .code,
                "reader_approval_mismatch"
            );
            // Use the same controller and loopback archive as the live ready route.
            let approve_first = || {
                let request_approval = |body: &Value| {
                    renew_now().unwrap();
                    let before = etag();
                    let reply = approve(body);
                    assert_eq!(etag(), before, "approval must not renew Pending");
                    reply
                };
                for (path, value) in [
                    ("/reader_operation_id", json!(op)),
                    ("/writer_projection_sha256", json!("0".repeat(64))),
                    (
                        "/approval_draft/approval/reader_profile",
                        json!("0".repeat(64)),
                    ),
                    (
                        "/approval_draft/approval/endpoint",
                        json!("https://other.internal"),
                    ),
                    ("/reader/max_replicas", json!(2)),
                ] {
                    let mut wrong = approval.clone();
                    *wrong.pointer_mut(path).unwrap() = value;
                    assert_eq!(request_approval(&wrong).0, StatusCode::CONFLICT, "{path}");
                }
                assert_eq!(
                    dispatch().err().unwrap().code,
                    "reader_approval_unavailable"
                );
                for duplicate in [false, true] {
                    let (status, reply) = request_approval(&approval);
                    assert_eq!(status, StatusCode::OK, "{}", reply["error"]["code"]);
                    let view = &reply["reader_approval"];
                    assert_eq!(view["duplicate"], duplicate);
                    assert_eq!(view["operation_id"], *op);
                    assert_eq!(view["reader_operation_id"], reader_op);
                    assert_eq!(
                        view["reader_profile"],
                        prepared["approval_draft"]["approval"]["reader_profile"]
                    );
                    assert!(view.get("approval").is_none());
                }
                let events = rest
                    .service
                    .admin
                    .audit_log
                    .as_ref()
                    .unwrap()
                    .tail(20)
                    .unwrap();
                assert_eq!(
                    events
                        .iter()
                        .filter(
                            |event| event["event"] == "tenant_deployment_readers_approved"
                                && event["operation_id"] == *op
                                && event["actor"] == intent.principal
                        )
                        .count(),
                    1
                );
                assert_eq!(d.objects.read().unwrap().1, control_version);
                assert_eq!(reopened.read_authority().unwrap().unwrap(), serving);
                assert!(
                    !dir.path()
                        .join(format!("tenant-reader-token-{tenant}.key"))
                        .exists()
                );
                let (resolved, verified) = dispatch().unwrap();
                assert_eq!((resolved.min_replicas, resolved.max_replicas), (1, 3));
                assert!(resolved.key_secret_ref.is_some());
                assert_eq!(
                    resolved.endpoint,
                    format!(
                        "https://{}.internal.blue-1.westus2.azurecontainerapps.io",
                        aca::bound_app_name(reader_op, "reader").unwrap()
                    )
                );
                let verified = verified.unwrap();
                assert_eq!(verified.target().source_revision, before.revision);
                assert!(d.ops.journal(reader_op).unwrap().steps.is_empty());
                (resolved, verified)
            };
            let dispatched = check_successor_https(
                &d,
                &intent,
                &probe,
                &writer["bootstrap"]["plan"],
                service,
                mount,
                connect,
                None,
                approve_first,
                |proof, (resolved, verified)| {
                    activation::first_reader(
                        &d,
                        &intent,
                        &loaded.intent,
                        proof,
                        &resolved,
                        reader_inputs::CredentialEnrollment {
                            port: &reopened,
                            verified: &verified,
                        },
                        &exact_plan["bootstrap"],
                    )
                },
            )
            .expect("activation exercise");
            // Withdrawn: the scheduler refuses, writing nothing.
            let withdrawn = etag();
            assert_eq!(approve(&approval).1["error"]["code"], "readiness_unproven");
            // Planning uses the original operator's renewal, not the caller's
            // bootstrap settings. Even a fresh plan must not re-open admission.
            let path = format!("/v1/admin/tenant-deployment-operations/{op}/reader-plan");
            let preview = |input: &Value| {
                rt.block_on(rest.call("POST", &path, Some(input["step"]["reader"].clone())))
            };
            let before_plan = d.ops.read_journal(op).unwrap();
            let fresh_op = exact_plan["bootstrap"]["reader_operation_id"]
                .as_str()
                .unwrap();
            assert!(d.ops.read_intent(fresh_op).unwrap().is_none());
            for (input, expected) in [(&small, &exact_plan), (&readers, &planned)] {
                let (status, reply) = preview(input);
                assert_eq!(status, StatusCode::OK, "{}", reply["error"]["code"]);
                assert_eq!(reply["operation_id"], *op);
                assert_eq!(reply["tenant_id"], *tenant);
                assert_eq!(reply["reader_plan"], expected["bootstrap"]);
            }
            assert!(d.ops.read_intent(fresh_op).unwrap().is_none());
            assert_eq!(
                preview(&changed).1["error"]["code"],
                "operation_request_conflict"
            );
            assert!(preview(&wrong).0.is_client_error());
            let mut controller = readers.clone();
            controller["step"]["reader"]["identity"]["client_id"] =
                json!(d.writer_publications.as_ref().unwrap().controller);
            assert_eq!(preview(&controller).0, StatusCode::UNPROCESSABLE_ENTITY);
            let reader = serde_json::from_value(readers["step"]["reader"].clone()).unwrap();
            assert_eq!(
                bootstrap_writer::reader_plan(&d, op, "other", reader)
                    .unwrap_err()
                    .code,
                "reader_plan_unbound"
            );
            assert_eq!(d.ops.read_journal(op).unwrap(), before_plan);
            assert_eq!(renew_now().unwrap_err().code, "projection_pending_changed");
            assert_eq!(etag(), withdrawn);
            fs::rename(&pending, &paused).unwrap();
            renew_now().unwrap();
            assert_eq!(preview(&readers).1["error"]["code"], "reader_plan_unbound");
            fs::rename(paused, pending).unwrap();
            assert_eq!(etag(), withdrawn);
            assert_eq!(d.objects.read().unwrap().1, control_version);
            assert_eq!(d.ops.journal(op).unwrap(), journal);
            assert_eq!(reopened.read_authority().unwrap().unwrap(), serving);
            let delayed_scale = strict_followers(
                &reopened,
                &dispatched,
                before.clone(),
                &key,
                put,
                snapshot,
                || {
                    dispatched.customer_traffic(
                        &intent,
                        &validator_token,
                        service,
                        mount,
                        &reopened,
                    )
                },
            );
            assert_eq!(d.objects.read().unwrap().1, control_version);
            assert!(d.ops.terminal(reader_op).unwrap().is_none());
            // The replacement snapshot now also includes the gateway's
            // collection creation and vector PUT as confirmed checkpoints.
            let next = reopened.read_authority().unwrap().unwrap().record;
            let (first, head) = (
                serving.record.head.as_ref().unwrap(),
                next.head.as_ref().unwrap(),
            );
            assert_eq!((head.epoch, head.sequence), (2, 6));
            assert_ne!(head.set_id, first.set_id);
            assert_ne!(head.manifest_sha256, first.manifest_sha256);
            let mut expected = serving.record.clone();
            expected.head = next.head.clone();
            expected.revision.clone_from(&next.revision);
            assert_eq!(next, expected);
            assert_eq!(
                plan(&readers).unwrap(),
                planned,
                "same writer after checkpoints"
            );
            d.ops.store.delete(&dispatch_name).unwrap();
            assert_eq!(
                preview(&readers).1["error"]["code"],
                "successor_deployment_mismatch"
            );
            assert!(d.ops.create(&dispatch_name, &delivery_intent.0).unwrap());
            assert_eq!(plan(&readers).unwrap(), planned);
            let review_name = d.ops.name(op, "successor-approval.json");
            let (saved, _) = d.ops.get(&review_name).unwrap().unwrap();
            d.ops.store.delete(&review_name).unwrap();
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "successor_approval_missing"
            );
            assert!(d.ops.get(&review_name).unwrap().is_none());
            let mut foreign: Value = serde_json::from_slice(&saved).unwrap();
            foreign["approval"]["binding_sha256"] = json!(sha256_hex(b"another claim source"));
            assert!(
                d.ops
                    .create(&review_name, &serde_json::to_vec(&foreign).unwrap())
                    .unwrap()
            );
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "successor_approval_mismatch"
            );
            d.ops.store.delete(&review_name).unwrap();
            assert!(d.ops.create(&review_name, &saved).unwrap());
            assert_eq!(
                preview(&readers).1["error"]["code"],
                "successor_approval_mismatch"
            );
            assert_eq!(
                plan(&readers).unwrap_err().code,
                "successor_deployment_mismatch"
            );
            assert_eq!(guards.current().unwrap().as_ref(), Some(&guard));
            assert_eq!(d.objects.read().unwrap().1, control_version);
            assert_eq!(put(0.03125), 7);
            delayed_scale.check_after_growth(&reopened);
            advanced = Some(reopened.read_authority().unwrap().unwrap().record);
        },
        |db| {
            if deployment == dedicated::DEPLOYMENT {
                return;
            }
            let probe = db.collection(&format!("t{tenant}__probe")).unwrap();
            assert_eq!(probe.get(1).unwrap().unwrap().vector, [1.0, 0.0]);
        },
    );
    // The full snapshot changed the set, not the confirmed position or claim.
    let mut advanced = advanced.expect("the live readers ran");
    let latest = reopened.read_authority().unwrap().unwrap().record;
    let prior = advanced.head.as_ref().unwrap();
    let head = latest.head.as_ref().unwrap();
    assert_ne!(head.set_id, prior.set_id);
    assert_ne!(latest.revision, advanced.revision);
    assert!(head.index_sha256.is_none());
    assert_eq!((head.epoch, head.sequence), (prior.epoch, prior.sequence));
    advanced.head.clone_from(&latest.head);
    advanced.revision.clone_from(&latest.revision);
    assert_eq!(latest, advanced);
    assert_eq!(guards.current().unwrap(), Some(guard));
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(d.objects.read().unwrap().1, control_version);
}

/// Two strict followers enrolled from the actual reader PUT while the writer is live:
/// each serves the first write, follows the second by its own step and
/// follows the third by polling, then rolls to a new pin and follows the fourth.
fn strict_followers(
    sets: &Sets,
    dispatched: &activation::Dispatched,
    transferred: crate::server::authority::Record,
    key: &crate::EncryptionKey,
    put: &mut dyn FnMut(f32) -> u64,
    snapshot: &mut dyn FnMut() -> crate::server::authority::HeadRef,
    customer_traffic: impl FnOnce() -> String,
) -> activation::DelayedReader {
    use crate::server::{
        ReaderApply, ReaderApplyConfig, ServeMode, Service,
        reader_apply::{self, Step, enrollment},
        serve_mode::unix_ms,
    };
    use std::time::{Duration, Instant};
    use tower::ServiceExt;
    let scratch = seed_tests::private_dir();
    let file = |name: &str| dispatched.file(name);
    let revision = dispatched.revision();
    let bytes = file("archive-target-g1");
    let target: Target = serde_json::from_slice(bytes).unwrap();
    let config: ReaderApplyConfig = serde_json::from_slice(file("reader-config-g1")).unwrap();
    let verified = enrollment::verify(
        sets,
        &target.prefix,
        bytes,
        enrollment::Expect {
            lifecycle: Some(transferred),
            route_binding_generation: 0,
        },
    )
    .unwrap();
    let anchor = verified.target();
    assert_eq!(config.enrollment_target.as_ref(), Some(anchor));
    assert_eq!((anchor.epoch, anchor.selected_head.sequence), (2, 0));
    let target_file = scratch.path().join("reader-target.json");
    fs::write(&target_file, bytes).unwrap();
    let enroll = |name: &str, strict: bool, encryption_key| {
        let mut projected: ReaderApplyConfig =
            serde_json::from_slice(file("reader-config-g1")).unwrap();
        projected.target_file = target_file.clone();
        projected.follower_dir = scratch.path().join(name);
        projected.encryption_key = Some(encryption_key);
        if !strict {
            projected.enrollment_target = None;
        }
        ReaderApply::enroll_for_installer(sets.clone(), projected, name, &revision)
    };
    assert_eq!(
        enroll("legacy", false, key.clone()).err().unwrap().code,
        "reader_enrollment_required"
    );
    assert!(enroll("wrong", true, crate::EncryptionKey::from_bytes([7; 32])).is_err());
    assert!(
        !scratch
            .path()
            .join("wrong/reader-a/database.vlite")
            .exists()
    );
    let pins = || sets.reader_pin_snapshot(&anchor.baseline_set_id).unwrap();
    assert!(pins().is_empty());
    let names = ["reader-one", "reader-two"];
    let mut readers = names.map(|name| {
        let apply = enroll(name, true, key.clone()).unwrap();
        let slot = scratch.path().join(name).join("reader-a/database.vlite");
        assert!(crate::Database::open_read_only(&slot).is_err());
        let db = crate::Database::open_read_only_encrypted(&slot, key).unwrap();
        assert_eq!(db.sequence, 1);
        assert_eq!(db.get(42).unwrap().unwrap().vector, vec![0.5; 3]);
        let service = Service::try_new_with_encryption_key(db, key.clone())
            .unwrap()
            .with_serve_mode(ServeMode::Reader)
            .unwrap()
            .with_reader_apply(&apply);
        let app = crate::server::router(service.clone());
        (apply, service, app)
    });
    let held = |set: &str| {
        let mut held: Vec<_> = sets
            .reader_pin_snapshot(set)
            .unwrap()
            .into_iter()
            .map(|pin| (pin.pin.id, pin.pin.reason))
            .collect();
        held.sort();
        held
    };
    let live = held(&anchor.baseline_set_id);
    assert_eq!(live.len(), 2);
    assert_ne!(live[0].0, live[1].0);
    for name in names {
        assert!(
            live.iter()
                .any(|(_, reason)| *reason == reader_apply::pin_reason(name))
        );
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let try_read = |app: &axum::Router| {
        let request = axum::http::Request::get("/v1/vectors/42")
            .body(axum::body::Body::empty())
            .unwrap();
        let reply = rt.block_on(app.clone().oneshot(request)).unwrap();
        let (parts, body) = reply.into_parts();
        let bytes = rt.block_on(axum::body::to_bytes(body, 4096)).unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        if parts.status == StatusCode::SERVICE_UNAVAILABLE {
            // Strict readers refuse reads during the post-swap authority check.
            assert_eq!(body["error"]["code"], "reader_stale");
            return None;
        }
        assert_eq!(parts.status, StatusCode::OK);
        assert_eq!(parts.headers["x-vlite-epoch"], "2");
        assert_eq!(parts.headers["x-vlite-lineage"], anchor.lineage);
        let sequence = parts.headers["x-vlite-applied-sequence"]
            .to_str()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        Some((sequence, body["vector"].clone()))
    };
    let read = |app: &axum::Router| try_read(app).expect("confirmed reader");
    let first = (1, json!([0.5, 0.5, 0.5]));
    let second = (2, json!([0.25, 0.25, 0.25]));
    for (_, _, app) in &readers {
        assert_eq!(read(app), first);
    }
    // A changed write through the live writer while both are enrolled: each
    // follower advances only by its own step, on its own pin.
    assert_eq!(put(0.25), 2);
    let [(one, one_service, one_app), (two, two_service, two_app)] = &readers;
    assert_eq!(one.step(one_service, unix_ms()), Step::Swapped);
    assert_eq!(read(one_app), second);
    assert_eq!(read(two_app), first, "not until its own step");
    assert_eq!(two.step(two_service, unix_ms()), Step::Swapped);
    for (apply, service, app) in &readers {
        assert_eq!(apply.step(service, unix_ms()), Step::Confirmed);
        assert_eq!(read(app), second);
    }
    assert_eq!(held(&anchor.baseline_set_id), live);
    verified.reverify(sets).unwrap();
    for (apply, service, _) in &mut readers {
        apply.start(service.clone());
    }
    assert_eq!(put(0.125), 3);
    let third = (3, json!([0.125, 0.125, 0.125]));
    let converge = |prior: &(u64, Value), next: &(u64, Value)| {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut advanced = [false; 2];
        loop {
            assert!(
                Instant::now() < deadline,
                "reader polling timed out: {advanced:?}"
            );
            for (i, (_, service, app)) in readers.iter().enumerate() {
                assert!(service.reader_failure().is_none(), "{}", names[i]);
                if let Some(seen) = try_read(app) {
                    if &seen == next {
                        advanced[i] = true;
                    } else {
                        assert!(!advanced[i], "reader regressed: {}", names[i]);
                        assert_eq!(&seen, prior);
                    }
                }
            }
            if advanced == [true, true] {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    converge(&second, &third);
    assert_eq!(held(&anchor.baseline_set_id), live);
    verified.reverify(sets).unwrap();

    let rolled = snapshot();
    assert_ne!(rolled.set_id, anchor.baseline_set_id);
    assert_eq!((rolled.epoch, rolled.sequence), (2, 3));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "reader rollover timed out");
        for (i, (_, service, app)) in readers.iter().enumerate() {
            assert!(service.reader_failure().is_none(), "{}", names[i]);
            if let Some(seen) = try_read(app) {
                assert_eq!(seen, third, "reader regressed: {}", names[i]);
            }
        }
        // A retiring pin can disappear between LIST and GET. Wait for
        // retirement before taking the strict evidence snapshots.
        if sets
            .reader_pins()
            .unwrap()
            .iter()
            .all(|(set, _)| set != &anchor.baseline_set_id)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(pins().is_empty());
    let moved = held(&rolled.set_id);
    assert_eq!(moved.len(), 2);
    assert_ne!(moved[0].0, moved[1].0);
    for (name, (_, service, _)) in names.iter().zip(&readers) {
        let (id, _) = moved
            .iter()
            .find(|(_, reason)| *reason == reader_apply::pin_reason(name))
            .unwrap();
        assert_eq!(
            service
                .reader
                .as_ref()
                .unwrap()
                .observation()
                .unwrap()
                .pinned,
            Some(reader_apply::PinnedSet::new(&rolled.set_id, id))
        );
    }
    for (old, reason) in &live {
        assert!(moved.iter().all(|(new, _)| new != old));
        assert!(moved.iter().any(|(_, new)| new == reason));
    }
    verified.reverify(sets).unwrap();
    let (meta, prefix) = sets.coordination();
    let prior = meta
        .get(&format!("{prefix}authority.json"), 65_536)
        .unwrap();
    assert_eq!(put(0.0625), 4);
    converge(&third, &(4, json!([0.0625, 0.0625, 0.0625])));
    assert_eq!(held(&rolled.set_id), moved);
    assert!(pins().is_empty());
    let head = sets.read_authority().unwrap().unwrap().record.head.unwrap();
    assert_eq!((head.sequence, &head.set_id), (4, &rolled.set_id));
    verified.reverify(sets).unwrap();
    dispatched.resume(sets);
    let delayed = dispatched.publish(
        sets,
        prior,
        names,
        readers.each_ref().map(|(_, service, _)| service.clone()),
    );
    let collection = customer_traffic();
    let deadline = Instant::now() + Duration::from_secs(30);
    for (_, service, app) in &readers {
        while !matches!(try_read(app), Some((6, _))) {
            assert!(service.reader_failure().is_none());
            assert!(Instant::now() < deadline, "gateway write not applied");
            std::thread::sleep(Duration::from_millis(100));
        }
        let name = collection.clone();
        let vector = rt
            .block_on(service.run_read(move |db| {
                assert_eq!(db.sequence, 6);
                Ok(db.collection(&name)?.get(1)?.unwrap().vector.clone())
            }))
            .unwrap();
        assert_eq!(vector, [1.0, 0.0]);
    }
    for (apply, service, _) in readers {
        apply.stop();
        assert!(service.reader_failure().is_none());
    }
    assert!(sets.reader_pins().unwrap().is_empty());
    delayed
}
