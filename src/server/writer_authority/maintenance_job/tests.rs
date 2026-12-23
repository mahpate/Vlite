use super::*;
use crate::server::{
    cloud_backup::fake::{Fault, Memory, Op},
    cloud_recovery::tests::{Env, setup_ha},
    writer_authority::tests::{OP, attached, enroll, serving_writer},
};

/// 12:00 UTC on some day.
const NOON: u64 = 12 * 3_600_000;

fn cmd(env: &Env, verb: &str, extra: &[&str]) -> Result<Value, String> {
    cmd_keyed(env, verb, extra, KeyEnv::default())
}

fn cmd_keyed(env: &Env, verb: &str, extra: &[&str], key_env: KeyEnv) -> Result<Value, String> {
    let mut args: Vec<OsString> = vec![verb.into()];
    args.push("--target-file".into());
    args.push(env.dir.path().join("target.json").into_os_string());
    args.push("--operation-id".into());
    args.push(OP.into());
    args.extend(extra.iter().map(OsString::from));
    maintenance_command_with(&args, key_env, |_, _| Ok(attached(env)), || NOON)
}

fn freeze(env: &Env) -> Result<Value, String> {
    let record = attached(env).store.read().unwrap().record;
    let epoch = record.epoch.to_string();
    cmd(
        env,
        "freeze",
        &[
            "--expected-epoch",
            &epoch,
            "--expected-revision",
            &record.revision,
        ],
    )
}

fn db_arg(database: &Path) -> &str {
    database.to_str().unwrap()
}

fn run(env: &Env, database: &Path, admin: Option<&Path>) -> Result<Value, String> {
    let mut extra = vec![
        "--database",
        db_arg(database),
        "--writer-stopped",
        "confirmed",
    ];
    if let Some(admin) = admin {
        extra.extend(["--admin-dir", admin.to_str().unwrap()]);
    }
    cmd(env, "run", &extra)
}

fn original(database: &Path) -> PathBuf {
    suffixed(database, &format!(".pre-maintenance-{OP}"))
}

fn admin_dir(env: &Env) -> PathBuf {
    let admin = env.dir.path().join("admin");
    std::fs::create_dir_all(admin.join("keys")).unwrap();
    std::fs::write(admin.join("accounts.json"), b"{\"accounts\":[]}").unwrap();
    std::fs::write(admin.join("keys").join("k1.json"), b"{\"key\":1}").unwrap();
    admin
}

fn code(error: &str) -> &str {
    error.split(':').next().unwrap()
}

fn job(env: &Env) -> Job {
    let store = attached(env).store;
    Job {
        log: Log::new(&store, OP),
        store,
        op: OP.into(),
        key: None,
    }
}

/// A writer starting from the handoff, as the app's startup does.
fn start_writer(env: &Env, database: &Path) {
    let mut authority = attached(env);
    authority.prepare_database(database).unwrap().unwrap();
    let service = enroll(database, authority).unwrap();
    assert!(service.writer_fence.needs_fresh_base());
}

#[test]
fn freeze_run_start_finalize_compacts_and_preserves_identity() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let admin = admin_dir(&env);
    let admin_before = admin_digest(&admin).unwrap();
    let lineage_before = crate::maintenance::inspect_detail(&database)
        .unwrap()
        .lineage;
    let before = std::fs::metadata(&database).unwrap().len();
    let serving = store.read().unwrap().record;
    let frozen = freeze(&env).unwrap();
    assert_eq!(frozen["journal"]["step"], "frozen");
    assert_eq!(frozen["authority"]["maintenance"]["state"], "frozen");
    // A repeated freeze with the same arguments is idempotent.
    let epoch = serving.epoch.to_string();
    let again = cmd(
        &env,
        "freeze",
        &[
            "--expected-epoch",
            &epoch,
            "--expected-revision",
            &serving.revision,
        ],
    )
    .unwrap();
    assert_eq!(again["journal"]["step"], "frozen");
    let report = run(&env, &database, Some(&admin)).unwrap();
    assert_eq!(report["journal"]["step"], "ready");
    assert_eq!(report["journal"]["outcome"], "compacted");
    assert!(original(&database).exists(), "the original is preserved");
    assert!(!suffixed(&database, &format!(".maintenance-{OP}")).exists());
    // A rerun after success is a no-op.
    assert_eq!(
        run(&env, &database, Some(&admin)).unwrap()["journal"]["step"],
        "ready"
    );
    assert_eq!(
        code(&cmd(&env, "finalize", &["--database", db_arg(&database)]).unwrap_err()),
        "maintenance_not_consumed"
    );
    start_writer(&env, &database);
    assert_eq!(env.pins(), 0, "no archived base was restored");
    let done = cmd(&env, "finalize", &["--database", db_arg(&database)]).unwrap();
    assert_eq!(done["journal"]["step"], "finalized");
    assert!(done["journal"]["reclaimed_bytes"].as_u64().unwrap() > 0);
    assert!(!original(&database).exists());
    assert!(std::fs::metadata(&database).unwrap().len() < before);
    assert_eq!(admin_digest(&admin).unwrap(), admin_before);
    let db = crate::Database::open_read_only(&database).unwrap();
    assert_eq!(db.get(99).unwrap().unwrap().payload, b"unarchived");
    assert!(db.get(6).unwrap().is_some() && db.get(100).unwrap().is_none());
    db.close().unwrap();
    assert_eq!(
        crate::maintenance::inspect_detail(&database)
            .unwrap()
            .lineage,
        lineage_before
    );
    // Finalize is idempotent; status reports the final journal.
    cmd(&env, "finalize", &["--database", db_arg(&database)]).unwrap();
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "finalized"
    );
}

#[test]
fn run_resumes_after_a_crash_between_the_install_renames() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    // Abandon the job right after it journals Installing and moves the
    // source aside.
    let lineage = store.read().unwrap().record.lineage;
    let work = suffixed(&database, &format!(".maintenance-{OP}"));
    let source = facts(&database, &lineage, None).unwrap();
    let candidate = work.join("candidate.vlite");
    std::fs::create_dir_all(&work).unwrap();
    crate::maintenance::compact_identity_preserving(
        &database,
        work.join("staging"),
        &candidate,
        true,
    )
    .unwrap();
    let built = facts(&candidate, &lineage, None).unwrap();
    let job = job(&env);
    let (mut journal, etag) = job.journal().unwrap();
    journal.source = Some(source);
    journal.candidate = Some(built.clone());
    journal.step = Step::Installing;
    job.log.write(&mut journal, Some(&etag)).unwrap();
    std::fs::rename(&database, original(&database)).unwrap();
    let report = run(&env, &database, None).unwrap();
    assert_eq!(report["journal"]["step"], "ready");
    assert_eq!(sha(&database).unwrap().unwrap(), built.sha256);
    start_writer(&env, &database);
    let db = crate::Database::open_read_only(&database).unwrap();
    assert_eq!(db.get(99).unwrap().unwrap().payload, b"unarchived");
    db.close().unwrap();
}

/// Journals Installing with a built candidate, as a job that died right
/// after compaction would; returns the source and candidate facts and the
/// candidate's path.
#[cfg(unix)]
fn journal_installing(env: &Env, database: &Path, lineage: &str) -> (Facts, Facts, PathBuf) {
    let work = suffixed(database, &format!(".maintenance-{OP}"));
    let source = facts(database, lineage, None).unwrap();
    let candidate = work.join("candidate.vlite");
    std::fs::create_dir_all(&work).unwrap();
    crate::maintenance::compact_identity_preserving(
        database,
        work.join("staging"),
        &candidate,
        true,
    )
    .unwrap();
    let built = facts(&candidate, lineage, None).unwrap();
    let job = job(env);
    let (mut journal, etag) = job.journal().unwrap();
    journal.source = Some(source.clone());
    journal.candidate = Some(built.clone());
    journal.step = Step::Installing;
    job.log.write(&mut journal, Some(&etag)).unwrap();
    (source, built, candidate)
}

/// An NFS link move interrupted before its unlink leaves both names on one
/// inode, at either install move or at abort's reinstall. Run and abort each
/// finish it in their own direction and keep the exact source or candidate.
#[cfg(unix)]
#[test]
fn run_and_abort_finish_an_interrupted_link_move() {
    for (boundary, then_abort) in [(1, false), (2, false), (1, true), (2, true)] {
        let (env, store, owner) = setup_ha();
        let database = serving_writer(&env, &store, &owner);
        freeze(&env).unwrap();
        let lineage = store.read().unwrap().record.lineage;
        let (source, built, candidate) = journal_installing(&env, &database, &lineage);
        std::fs::hard_link(&database, original(&database)).unwrap();
        if boundary == 2 {
            std::fs::remove_file(&database).unwrap();
            std::fs::hard_link(&candidate, &database).unwrap();
        }
        let case = format!("boundary {boundary} abort {then_abort}");
        if then_abort {
            let report = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap();
            assert_eq!(report["journal"]["outcome"], "original", "{case}");
            assert_eq!(sha(&database).unwrap().unwrap(), source.sha256, "{case}");
        } else {
            let report = run(&env, &database, None).unwrap();
            assert_eq!(report["journal"]["step"], "ready", "{case}");
            assert_eq!(sha(&database).unwrap().unwrap(), built.sha256, "{case}");
            assert_eq!(
                sha(&original(&database)).unwrap().unwrap(),
                source.sha256,
                "{case}"
            );
            // The reinstall itself interrupted: original and database share
            // the source inode; abort keeps the database name.
            std::fs::remove_file(&database).unwrap();
            std::fs::hard_link(original(&database), &database).unwrap();
            let report = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap();
            assert_eq!(report["journal"]["outcome"], "original", "{case}");
            assert_eq!(sha(&database).unwrap().unwrap(), source.sha256, "{case}");
        }
        assert!(!original(&database).exists(), "{case}");
        start_writer(&env, &database);
        let db = crate::Database::open_read_only(&database).unwrap();
        assert_eq!(
            db.get(99).unwrap().unwrap().payload,
            b"unarchived",
            "{case}"
        );
        db.close().unwrap();
    }
}

/// Linux NFS (simulated: NFS magic, `RENAME_NOREPLACE` rejected): run and
/// abort install by link and unlink; on SMB the same run moves nothing.
#[cfg(target_os = "linux")]
#[test]
fn run_and_abort_install_by_link_on_nfs_and_refuse_smb() {
    use crate::server::cloud_recovery::{
        CIFS_SUPER_MAGIC, NFS_SUPER_MAGIC, clear_simulated_file_system, simulate_file_system,
        simulate_noreplace_rejected,
    };
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let source = sha(&database).unwrap().unwrap();
    freeze(&env).unwrap();
    simulate_noreplace_rejected(true);
    simulate_file_system(|_| Some(Ok(CIFS_SUPER_MAGIC)));
    let error = run(&env, &database, None).unwrap_err();
    assert!(error.contains("SMB/CIFS"), "{error}");
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    assert!(!original(&database).exists());
    simulate_file_system(|_| Some(Ok(NFS_SUPER_MAGIC)));
    let report = run(&env, &database, None);
    let abort = cmd(&env, "abort", &["--database", db_arg(&database)]);
    simulate_noreplace_rejected(false);
    clear_simulated_file_system();
    assert_eq!(report.unwrap()["journal"]["step"], "ready");
    assert_eq!(abort.unwrap()["journal"]["outcome"], "original");
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    assert!(!original(&database).exists());
}

#[test]
fn run_refuses_a_changed_source_and_discard_needs_acknowledgement() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    // A first attempt journals the source facts, then dies in compaction.
    let job = job(&env);
    let (mut journal, etag) = job.journal().unwrap();
    journal.source = Some(facts(&database, &store.read().unwrap().record.lineage, None).unwrap());
    journal.step = Step::Compacting;
    job.log.write(&mut journal, Some(&etag)).unwrap();
    // A writer that was not really stopped keeps writing.
    let mut db = crate::Database::open(&database).unwrap();
    db.put(77, &[1.0, 2.0, 3.0], b"late").unwrap();
    db.close().unwrap();
    let error = run(&env, &database, None).unwrap_err();
    assert_eq!(code(&error), "maintenance_source_changed", "{error}");
    assert!(!original(&database).exists());
    assert_eq!(
        store.read().unwrap().record.maintenance.unwrap().state,
        MaintenanceState::Frozen
    );
    // Abort refuses to hand off a file that is not the journaled original.
    let error = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap_err();
    assert_eq!(code(&error), "maintenance_source_changed", "{error}");
    // Discard needs the explicit acknowledgement.
    let error = cmd(&env, "discard", &[]).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    let report = cmd(
        &env,
        "discard",
        &["--acknowledge-unarchived-loss", "discard"],
    )
    .unwrap();
    assert_eq!(report["journal"]["step"], "discarded");
    assert!(store.read().unwrap().record.maintenance.is_none());
}

#[test]
fn abort_after_run_reinstalls_the_original() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let source = sha(&database).unwrap().unwrap();
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    assert_ne!(sha(&database).unwrap().unwrap(), source);
    let report = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap();
    assert_eq!(report["journal"]["step"], "aborted");
    assert_eq!(report["journal"]["outcome"], "original");
    assert_eq!(report["reason"], "aborted");
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    assert!(!original(&database).exists());
    let maintenance = store.read().unwrap().record.maintenance.unwrap();
    assert_eq!(maintenance.state, MaintenanceState::Ready);
    assert_eq!(maintenance.outcome, Some(MaintenanceOutcome::Original));
    start_writer(&env, &database);
    assert_eq!(env.pins(), 0);
    let db = crate::Database::open_read_only(&database).unwrap();
    assert_eq!(db.get(99).unwrap().unwrap().payload, b"unarchived");
    db.close().unwrap();
    // After the claim, abort cannot rewind.
    let error = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap_err();
    assert_eq!(code(&error), "maintenance_already_consumed", "{error}");
    let done = cmd(&env, "finalize", &["--database", db_arg(&database)]).unwrap();
    assert_eq!(done["journal"]["reclaimed_bytes"], 0);
}

#[test]
fn argument_and_window_refusals_change_nothing() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let db = db_arg(&database);
    let error = cmd(&env, "run", &["--database", db]).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    let error = cmd(&env, "run", &["--database", db, "--writer-stopped", "yes"]).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    let error = run(&env, &database, None).unwrap_err();
    assert_eq!(code(&error), "maintenance_not_frozen", "{error}");
    let mut args: Vec<OsString> = ["status", "--target-file", "t", "--operation-id", "ABC"]
        .iter()
        .map(OsString::from)
        .collect();
    let error =
        maintenance_command_with(&args, KeyEnv::default(), |_, _| Ok(attached(&env)), || NOON)
            .unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    args[4] = OP.into();
    args[0] = "compact".into();
    let error =
        maintenance_command_with(&args, KeyEnv::default(), |_, _| Ok(attached(&env)), || NOON)
            .unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    freeze(&env).unwrap();
    let windowed = |window: &str| {
        cmd(
            &env,
            "run",
            &[
                "--database",
                db,
                "--writer-stopped",
                "confirmed",
                "--window",
                window,
            ],
        )
    };
    let error = windowed("01:00-03:00").unwrap_err();
    assert_eq!(code(&error), "maintenance_outside_window", "{error}");
    let error = windowed("1:00-03:00").unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
    assert!(!original(&database).exists());
    // A window that wraps midnight and holds noon admits the run.
    windowed("11:00-10:00").unwrap();
    // A freeze for another epoch is refused once the operation moved on.
    let error = cmd(
        &env,
        "freeze",
        &[
            "--expected-epoch",
            "5",
            "--expected-revision",
            "00000000000000000000000000000000",
        ],
    )
    .unwrap_err();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
}

#[test]
fn window_parsing_and_wrapping() {
    assert_eq!(parse_window("22:00-02:30"), Some((1320, 150)));
    assert_eq!(parse_window("02:00-02:00"), None);
    assert_eq!(parse_window("24:00-01:00"), None);
    let at = |h: u64, m: u64| (h * 60 + m) * 60_000 + 5 * 86_400_000;
    assert!(in_window((1320, 150), at(23, 0)));
    assert!(in_window((1320, 150), at(1, 0)));
    assert!(!in_window((1320, 150), at(2, 30)));
    assert!(in_window((60, 120), at(1, 59)));
    assert!(!in_window((60, 120), at(2, 0)));
}

#[test]
fn an_unconfirmed_journal_write_resolves_by_readback_or_refuses() {
    for fault in [Fault::After, Fault::Before] {
        let (env, store, owner) = setup_ha();
        let database = serving_writer(&env, &store, &owner);
        freeze(&env).unwrap();
        env.meta
            .fault(Op::Put, &format!("maintenance/{OP}"), fault, 0, 1);
        let result = run(&env, &database, None);
        if fault == Fault::After {
            // Applied: the readback matches and the run carries on.
            assert_eq!(result.unwrap()["journal"]["step"], "ready");
        } else {
            let error = result.unwrap_err();
            assert_eq!(code(&error), "maintenance_unresolved", "{error}");
            assert!(!original(&database).exists(), "nothing was installed");
            assert_eq!(
                run(&env, &database, None).unwrap()["journal"]["step"],
                "ready"
            );
        }
    }
}

fn schedule_options(database: &Path, admin: Option<&Path>) -> ScheduleOptions {
    ScheduleOptions {
        database: database.to_path_buf(),
        admin: admin.map(Path::to_path_buf),
        work: None,
        window: parse_window("11:00-13:00").unwrap(),
        stop_timeout: 0,
        claim_timeout: 0,
        min_interval_ms: 20 * 3_600_000,
        sealed: false,
        key: None,
    }
}

fn tick(env: &Env, options: &ScheduleOptions, at: u64) -> Result<Value, String> {
    scheduled(attached(env).store, options, &|| at)
}

fn pointer(env: &Env) -> Option<Schedule> {
    let store = attached(env).store;
    let key = format!("{}maintenance/scheduled.json", store.prefix());
    store
        .objects()
        .get(&key, MAX_JOURNAL_BYTES)
        .ok()
        .map(|blob| serde_json::from_slice(&blob.bytes).unwrap())
}

/// The pointer a scheduled execution of `OP` records before it freezes.
fn schedule_op(env: &Env) {
    let store = attached(env).store;
    let schedule = Schedule {
        schema: SCHEDULE_SCHEMA.into(),
        operation_id: OP.into(),
        started_unix_ms: NOON,
    };
    let key = format!("{}maintenance/scheduled.json", store.prefix());
    let body = serde_json::to_vec(&schedule).unwrap();
    store.objects().put(&key, &body, Cond::Create).unwrap();
}

/// The fenced writer's own handle on the database, holding its OS lock.
fn writer_lock(database: &Path) -> std::fs::File {
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(database)
        .unwrap();
    held.try_lock().unwrap();
    held
}

/// Counts every later authority read until another hook replaces it.
fn count_reads(
    meta: &std::sync::Arc<Memory>,
    reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) {
    let again = meta.clone();
    meta.hook(Op::Get, "authority.json", move || {
        reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        count_reads(&again, reads);
    });
}

/// A fenced writer exiting just after a probe of its OS lock is seen
/// promptly, not a whole remote poll later. The restarted writer's claim is
/// still polled at the remote cadence, the wait ending at its timeout.
#[test]
fn scheduled_probes_the_writer_promptly_and_the_claim_at_the_remote_cadence() {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = |stop_timeout, claim_timeout| ScheduleOptions {
        stop_timeout,
        claim_timeout,
        ..schedule_options(&database, None)
    };
    freeze(&env).unwrap();
    schedule_op(&env);
    let held = writer_lock(&database);
    // Compaction's first journal write follows the probe that saw the exit.
    let compacting = Arc::new(Mutex::new(None));
    let seen = compacting.clone();
    env.meta
        .hook(Op::Put, &format!("maintenance/{OP}"), move || {
            *seen.lock().unwrap() = Some(Instant::now());
        });
    let exit = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
        Instant::now()
    });
    let ready = tick(&env, &options(30, 0), NOON).unwrap();
    let exited = exit.join().unwrap();
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");
    let compacting = compacting.lock().unwrap().expect("compaction ran");
    let noticed = compacting.saturating_duration_since(exited);
    assert!(
        noticed < Duration::from_secs(2),
        "exit seen after {noticed:?}"
    );
    // Resumed waits for the claim, identical but for their timeout: one
    // more second waited costs at most one more read of the handoff.
    let mut awaited = Vec::new();
    for claim_timeout in [0, 1] {
        let reads = Arc::new(AtomicUsize::new(0));
        count_reads(&env.meta, reads.clone());
        let started = Instant::now();
        let waiting = tick(&env, &options(0, claim_timeout), NOON).unwrap();
        assert_eq!(waiting["stage"], "awaiting_writer", "{waiting}");
        awaited.push((reads.load(Ordering::SeqCst), started.elapsed()));
    }
    let [(once, _), (polled, waited)] = awaited[..] else {
        unreachable!()
    };
    assert!(
        polled <= once + 1,
        "{polled} reads over a second, {once} at once"
    );
    assert!(
        (Duration::from_secs(1)..Duration::from_secs(4)).contains(&waited),
        "claim awaited for {waited:?}"
    );
}

/// A writer still running at the stop timeout is refused then, not up to a
/// whole poll later, with the database and the frozen handoff untouched; a
/// failing probe is refused at once, not retried until the timeout.
#[test]
fn scheduled_refuses_a_writer_still_running_at_the_stop_timeout() {
    use std::time::{Duration, Instant};
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = |stop_timeout| ScheduleOptions {
        stop_timeout,
        ..schedule_options(&database, None)
    };
    let source = sha(&database).unwrap().unwrap();
    let held = writer_lock(&database);
    let started = Instant::now();
    let error = tick(&env, &options(1), NOON).unwrap_err();
    let waited = started.elapsed();
    drop(held);
    assert_eq!(code(&error), "maintenance_writer_running", "{error}");
    assert!(
        (Duration::from_secs(1)..Duration::from_secs(4)).contains(&waited),
        "refused after {waited:?}"
    );
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    let maintenance = store.read().unwrap().record.maintenance.unwrap();
    assert_eq!(maintenance.state, MaintenanceState::Frozen);
    let moved = env.dir.path().join("elsewhere.vlite");
    std::fs::rename(&database, &moved).unwrap();
    let started = Instant::now();
    let error = tick(&env, &options(30), NOON).unwrap_err();
    let waited = started.elapsed();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
    assert!(waited < Duration::from_secs(4), "refused after {waited:?}");
    assert!(!database.exists());
    assert_eq!(sha(&moved).unwrap().unwrap(), source);
}

/// Only the start of a wait on the writer's lock probes promptly; a lock
/// held longer, and the remote handoff, are probed at the remote cadence.
#[test]
fn writer_probes_back_off_to_the_remote_cadence() {
    let remote = Duration::from_secs(POLL_SECONDS);
    assert_eq!(writer_interval(Duration::ZERO), PROMPT_POLL);
    assert_eq!(writer_interval(PROMPT_FOR - PROMPT_POLL), PROMPT_POLL);
    assert_eq!(writer_interval(PROMPT_FOR), remote);
    assert_eq!(writer_interval(Duration::from_secs(900)), remote);
    assert_eq!(remote_interval(Duration::ZERO), remote);
}

#[test]
fn scheduled_waits_for_the_writer_then_compacts_and_finalizes() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let admin = admin_dir(&env);
    let admin_before = admin_digest(&admin).unwrap();
    let lineage = crate::maintenance::inspect_detail(&database)
        .unwrap()
        .lineage;
    let before = std::fs::metadata(&database).unwrap().len();
    let options = schedule_options(&database, Some(&admin));
    // The fenced writer has not exited yet: it still holds the lock.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&database)
        .unwrap();
    held.try_lock().unwrap();
    let error = tick(&env, &options, NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_writer_running", "{error}");
    let frozen = store.read().unwrap().record;
    assert_eq!(
        frozen.maintenance.as_ref().map(|m| m.state),
        Some(MaintenanceState::Frozen)
    );
    assert!(frozen.writer_id.is_none(), "the serving writer is fenced");
    drop(held);
    assert_eq!(std::fs::metadata(&database).unwrap().len(), before);
    // The next execution resumes, outside the window too, and installs
    // the candidate; the restarted writer has not claimed it yet.
    let ready = tick(&env, &options, NOON + 6 * 3_600_000).unwrap();
    assert_eq!(ready["scheduled"], "resumed");
    assert_eq!(ready["stage"], "awaiting_writer");
    assert_eq!(ready["journal"]["step"], "ready");
    let op = pointer(&env).unwrap().operation_id;
    assert_eq!(ready["journal"]["operation_id"], op.as_str());
    start_writer(&env, &database);
    let done = tick(&env, &options, NOON + 7 * 3_600_000).unwrap();
    assert_eq!(done["stage"], "finalized", "{done}");
    assert!(done["journal"]["reclaimed_bytes"].as_u64().unwrap() > 0);
    assert!(std::fs::metadata(&database).unwrap().len() < before);
    assert_eq!(admin_digest(&admin).unwrap(), admin_before);
    assert_eq!(
        crate::maintenance::inspect_detail(&database)
            .unwrap()
            .lineage,
        lineage
    );
    assert_eq!(env.pins(), 0, "no archived base was restored");
    // Inside the window but within the minimum interval: nothing starts.
    let again = tick(&env, &options, NOON + 3_600_000 / 2).unwrap();
    assert_eq!(again["reason"], "recently_maintained");
    assert_eq!(pointer(&env).unwrap().operation_id, op);
    assert!(store.read().unwrap().record.maintenance.is_none());
}

#[test]
fn scheduled_skips_or_refuses_without_touching_the_authority() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    let outside = tick(&env, &options, NOON + 6 * 3_600_000).unwrap();
    assert_eq!(outside["reason"], "outside_window");
    // Another execution holds the run lock.
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(suffixed(&database, ".maintenance.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let busy = tick(&env, &options, NOON).unwrap();
    assert_eq!(busy["reason"], "another_execution_running");
    drop(lock);
    let serving = store.read().unwrap().record;
    assert!(serving.maintenance.is_none() && serving.writer_id.is_some());
    assert!(pointer(&env).is_none());
    // An operator's handoff is not adopted by the schedule.
    freeze(&env).unwrap();
    let error = tick(&env, &options, NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
    // The CLI form parses the same options and refuses an operation id.
    let target = env.dir.path().join("target.json");
    let mut args: Vec<OsString> = vec![
        "scheduled".into(),
        "--target-file".into(),
        target.into_os_string(),
        "--database".into(),
        database.clone().into_os_string(),
        "--window".into(),
        "11:00-13:00".into(),
        "--stop-timeout-seconds".into(),
        "0".into(),
    ];
    let error =
        maintenance_command_with(&args, KeyEnv::default(), |_, _| Ok(attached(&env)), || NOON)
            .unwrap_err();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
    args.extend(["--operation-id".into(), OP.into()]);
    let error =
        maintenance_command_with(&args, KeyEnv::default(), |_, _| Ok(attached(&env)), || NOON)
            .unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
}

/// The execution crashed after journaling and recording the pointer but
/// before the freeze landed.
fn crashed_before_freeze(env: &Env, frozen_epoch: u64) -> String {
    let store = attached(env).store;
    let op = "0123456789abcdef0123456789abcdef".to_owned();
    let mut journal = Journal {
        schema: JOURNAL_SCHEMA.into(),
        operation_id: op.clone(),
        step: Step::Frozen,
        frozen_epoch,
        cut_revision: None,
        source: None,
        candidate: None,
        admin_sha256: None,
        outcome: None,
        reclaimed_bytes: None,
        updated_unix_ms: 0,
    };
    Log::new(&store, &op).write(&mut journal, None).unwrap();
    let schedule = Schedule {
        schema: SCHEDULE_SCHEMA.into(),
        operation_id: op.clone(),
        started_unix_ms: NOON,
    };
    store
        .objects()
        .put(
            &format!("{}maintenance/scheduled.json", store.prefix()),
            &serde_json::to_vec(&schedule).unwrap(),
            Cond::Create,
        )
        .unwrap();
    op
}

#[test]
fn scheduled_recovers_a_lost_ready_journal_write_before_or_after_the_claim() {
    for claim_first in [true, false] {
        let (env, store, owner) = setup_ha();
        let database = serving_writer(&env, &store, &owner);
        let options = schedule_options(&database, None);
        let op = crashed_before_freeze(&env, store.read().unwrap().record.epoch + 1);
        let observed = store.read().unwrap();
        store
            .maintenance_freeze(
                &observed,
                observed.record.epoch,
                &observed.record.revision,
                &op,
            )
            .unwrap();
        let meta = env.meta.clone();
        env.meta.hook(Op::Put, "authority.json", move || {
            meta.fault(Op::Put, "maintenance/", Fault::Refuse, 0, 1);
        });
        let error = tick(&env, &options, NOON).unwrap_err();
        assert_eq!(code(&error), "maintenance_journal_unavailable");
        let (intent, _) = Log::new(&store, &op).read().unwrap().unwrap();
        assert_eq!(intent.outcome, Some(MaintenanceOutcome::Compacted));
        let handoff = store.read().unwrap().record.maintenance.unwrap();
        assert_eq!(handoff.state, MaintenanceState::Ready);
        assert_eq!(handoff.operation_id, op);
        assert_eq!(handoff.database_sha256, sha(&database).unwrap());
        let saved = suffixed(&database, &format!(".pre-maintenance-{op}"));
        assert!(saved.exists());
        let later = NOON + 6 * 3_600_000;
        if !claim_first {
            let retry = tick(&env, &options, later).unwrap();
            assert_eq!(retry["journal"]["step"], "ready");
            assert_eq!(retry["stage"], "awaiting_writer");
        }
        start_writer(&env, &database);
        let active = sha(&database).unwrap();
        let done = tick(&env, &options, later).unwrap();
        assert_eq!(done["stage"], "finalized");
        assert_eq!(done["journal"]["outcome"], "compacted");
        assert!(done["journal"]["reclaimed_bytes"].as_u64().unwrap() > 0);
        assert_eq!(sha(&database).unwrap(), active);
        assert!(!saved.exists());
    }
}

#[test]
fn an_original_handoff_can_be_claimed_before_abort_journals_its_result() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, "authority.json", move || {
        meta.fault(Op::Put, "maintenance/", Fault::Refuse, 0, 1);
    });
    let args = ["--database", db_arg(&database)];
    let error = cmd(&env, "abort", &args).unwrap_err();
    assert_eq!(code(&error), "maintenance_journal_unavailable");
    start_writer(&env, &database);
    let done = cmd(&env, "finalize", &args).unwrap();
    assert_eq!(done["journal"]["outcome"], "original");
    assert_eq!(done["journal"]["reclaimed_bytes"], 0);
}

#[test]
fn no_space_recovery_retries_only_the_original_handoff() {
    let (env, store, _) = setup_ha();
    let database = env.dir.path().join("source.vlite");
    let before = sha(&database).unwrap();
    freeze(&env).unwrap();
    env.meta
        .fault(Op::Put, "authority.json", Fault::Refuse, 0, 1);
    run(&env, &database, None).unwrap_err();
    let pending = cmd(&env, "status", &[]).unwrap();
    assert_eq!(pending["authority"]["maintenance"]["state"], "frozen");
    assert_eq!(pending["journal"]["step"], "publishing");
    assert_eq!(pending["journal"]["outcome"], "original");
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, "authority.json", move || {
        meta.fault(Op::Put, "maintenance/", Fault::Refuse, 0, 1);
    });
    let error = run(&env, &database, None).unwrap_err();
    assert_eq!(code(&error), "maintenance_journal_unavailable");
    let ready = store.read().unwrap().record.maintenance.unwrap();
    assert_eq!(ready.outcome, Some(MaintenanceOutcome::Original));
    assert_eq!(ready.database_sha256, before);
    assert_eq!(
        run(&env, &database, None).unwrap()["journal"]["step"],
        "aborted"
    );
    start_writer(&env, &database);
    let done = job(&env).finalize(&database).unwrap();
    assert_eq!(done["journal"]["reclaimed_bytes"], 0);
    assert_eq!(sha(&database).unwrap(), before);
}

#[test]
fn a_refused_publication_intent_leaves_no_claimable_handoff() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    env.meta.fault(Op::Put, "maintenance/", Fault::Refuse, 2, 1);
    let error = run(&env, &database, None).unwrap_err();
    assert_eq!(code(&error), "maintenance_journal_unavailable");
    assert_eq!(
        store.read().unwrap().record.maintenance.unwrap().state,
        MaintenanceState::Frozen
    );
    assert!(original(&database).exists());
    assert_eq!(
        run(&env, &database, None).unwrap()["journal"]["step"],
        "ready"
    );
}

#[test]
fn a_legacy_install_reconciles_only_the_exact_visible_candidate() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    let job = job(&env);
    let (mut legacy, etag) = job.journal().unwrap();
    legacy.step = Step::Installing;
    legacy.outcome = None;
    job.log.write(&mut legacy, Some(&etag)).unwrap();
    let built = legacy.candidate.as_ref().unwrap();
    let mut observed = store.read().unwrap();
    for (outcome, seq, digest) in [
        (
            MaintenanceOutcome::Original,
            built.sequence,
            built.sha256.clone(),
        ),
        (
            MaintenanceOutcome::Compacted,
            built.sequence + 1,
            built.sha256.clone(),
        ),
        (
            MaintenanceOutcome::Compacted,
            built.sequence,
            "f".repeat(64),
        ),
    ] {
        observed = store
            .maintenance_ready(&observed, OP, seq, &digest, outcome)
            .unwrap();
        let error = run(&env, &database, None).unwrap_err();
        assert_eq!(code(&error), "maintenance_state_conflict");
        assert_eq!(job.journal().unwrap().0, legacy);
        assert_eq!(store.read().unwrap(), observed);
    }
    store
        .maintenance_ready(
            &observed,
            OP,
            built.sequence,
            &built.sha256,
            MaintenanceOutcome::Compacted,
        )
        .unwrap();
    assert_eq!(
        run(&env, &database, None).unwrap()["journal"]["step"],
        "ready"
    );
}

#[test]
fn abort_withdraws_the_old_candidate_before_switching_the_handoff() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    let prepared = store.read().unwrap();
    let candidate = sha(&database).unwrap();
    let source = sha(&original(&database)).unwrap();
    let args = ["--database", db_arg(&database)];
    env.meta
        .fault(Op::Put, "authority.json", Fault::Refuse, 0, 1);
    cmd(&env, "abort", &args).unwrap_err();
    assert_eq!(sha(&database).unwrap(), candidate);
    assert_eq!(sha(&original(&database)).unwrap(), source);
    env.meta
        .fault(Op::Put, "authority.json", Fault::Refuse, 1, 1);
    cmd(&env, "abort", &args).unwrap_err();
    assert_eq!(
        store.read().unwrap().record.maintenance.unwrap().state,
        MaintenanceState::Frozen
    );
    assert!(store.claim_maintenance(&prepared, OP, NOON).is_err());
    assert_eq!(sha(&database).unwrap(), source);
    let ready = cmd(&env, "abort", &args).unwrap();
    assert_eq!(ready["journal"]["outcome"], "original");
    start_writer(&env, &database);
    assert_eq!(
        job(&env).finalize(&database).unwrap()["journal"]["reclaimed_bytes"],
        0
    );
}

#[test]
fn a_transferred_base_proves_consumption_only_at_the_handoff_epoch_and_sequence() {
    for complete in [false, true] {
        let (env, store, owner) = setup_ha();
        let database = serving_writer(&env, &store, &owner);
        freeze(&env).unwrap();
        run(&env, &database, None).unwrap();
        let ready = store.read().unwrap();
        let sequence = ready.record.maintenance.as_ref().unwrap().sequence.unwrap();
        let (claim, claimed) = store.claim_maintenance(&ready, OP, NOON).unwrap();
        let mut head = claimed.record.base.clone().unwrap();
        head.epoch = claim.epoch;
        head.sequence = if complete { sequence } else { sequence - 1 };
        let served = store.advance_head(&claim, &claimed, head).unwrap();
        let next = store
            .prepare_transfer(&served, claim.epoch, &served.record.revision)
            .unwrap();
        store.claim(&next, NOON + 1).unwrap();
        let result = job(&env).finalize(&database);
        if complete {
            assert_eq!(result.unwrap()["journal"]["step"], "finalized");
            assert!(!original(&database).exists());
        } else {
            assert_eq!(code(&result.unwrap_err()), "maintenance_not_consumed");
            assert!(original(&database).exists());
        }
    }
}

#[test]
fn a_claim_cannot_finalize_another_operations_journal() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    start_writer(&env, &database);
    let job = job(&env);
    let (mut journal, etag) = job.journal().unwrap();
    journal.operation_id = "9".repeat(32);
    job.log.write(&mut journal, Some(&etag)).unwrap();
    assert_eq!(
        code(&job.finalize(&database).unwrap_err()),
        "maintenance_journal_invalid"
    );
    assert!(original(&database).exists());
}

#[test]
fn discard_without_its_journal_update_is_not_a_claim() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    let saved = sha(&original(&database)).unwrap().unwrap();
    env.meta.fault(Op::Put, "maintenance/", Fault::Refuse, 0, 1);
    let error = cmd(
        &env,
        "discard",
        &["--acknowledge-unarchived-loss", "discard"],
    )
    .unwrap_err();
    assert_eq!(code(&error), "maintenance_journal_unavailable");
    let discarded = store.read().unwrap();
    store.claim(&discarded, NOON).unwrap();
    let error = cmd(&env, "finalize", &["--database", db_arg(&database)]).unwrap_err();
    assert_eq!(code(&error), "maintenance_not_consumed");
    assert_eq!(sha(&original(&database)).unwrap(), Some(saved));
}

#[test]
fn scheduled_recovers_an_execution_that_crashed_before_the_freeze() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    let epoch = store.read().unwrap().record.epoch;
    crashed_before_freeze(&env, epoch + 1);
    let ready = tick(&env, &options, NOON).unwrap();
    assert_eq!(ready["scheduled"], "resumed");
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");

    // A journal whose freeze can no longer apply is abandoned untouched.
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    let before = store.read().unwrap().record;
    crashed_before_freeze(&env, before.epoch + 5);
    let abandoned = tick(&env, &options, NOON).unwrap();
    assert_eq!(abandoned["stage"], "abandoned");
    assert_eq!(abandoned["journal"]["step"], "discarded");
    let after = store.read().unwrap().record;
    assert_eq!(
        (after.epoch, after.revision),
        (before.epoch, before.revision)
    );
    assert!(
        !suffixed(
            &database,
            ".pre-maintenance-0123456789abcdef0123456789abcdef"
        )
        .exists()
    );
}

/// A scheduled execution that died in the install gap (the original saved
/// aside, the candidate not yet installed) resumes it. The fenced writer's
/// lock is probed on the preserved original, which the writer still holds
/// while it runs; once released the journaled candidate is installed, even
/// outside the window, and only it. Without either file at its name the gap
/// is still refused.
#[cfg(unix)]
#[test]
fn scheduled_resumes_the_install_gap_probing_the_preserved_original() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    freeze(&env).unwrap();
    let lineage = store.read().unwrap().record.lineage;
    let (source, built, candidate) = journal_installing(&env, &database, &lineage);
    schedule_op(&env);
    let writer = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&database)
        .unwrap();
    writer.try_lock().unwrap();
    std::fs::rename(&database, original(&database)).unwrap();
    let error = tick(&env, &options, NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_writer_running", "{error}");
    assert!(!database.exists());
    assert_eq!(sha(&candidate).unwrap().unwrap(), built.sha256);
    drop(writer);
    // A missing or wrong candidate refuses, keeping the preserved original
    // and the frozen handoff, and creates nothing at the database name.
    let kept = env.dir.path().join("kept.vlite");
    std::fs::rename(&candidate, &kept).unwrap();
    for wrong in [None, Some(b"not the candidate")] {
        if let Some(bytes) = wrong {
            std::fs::write(&candidate, bytes).unwrap();
        }
        let error = tick(&env, &options, NOON).unwrap_err();
        assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
        assert!(!database.exists());
        assert_eq!(sha(&original(&database)).unwrap().unwrap(), source.sha256);
        let maintenance = store.read().unwrap().record.maintenance.unwrap();
        assert_eq!(maintenance.state, MaintenanceState::Frozen);
    }
    std::fs::rename(&kept, &candidate).unwrap();
    // An unfinished operation resumes outside the window.
    let ready = tick(&env, &options, NOON + 6 * 3_600_000).unwrap();
    assert_eq!(ready["scheduled"], "resumed");
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");
    assert_eq!(sha(&database).unwrap().unwrap(), built.sha256);
    assert_eq!(sha(&original(&database)).unwrap().unwrap(), source.sha256);

    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    freeze(&env).unwrap();
    let lineage = store.read().unwrap().record.lineage;
    let (_, built, candidate) = journal_installing(&env, &database, &lineage);
    schedule_op(&env);
    std::fs::rename(&database, env.dir.path().join("elsewhere.vlite")).unwrap();
    let error = tick(&env, &options, NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
    assert!(!database.exists() && !original(&database).exists());
    assert_eq!(sha(&candidate).unwrap().unwrap(), built.sha256);
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "installing"
    );
}

/// The private install claim a provisioning seed install leaves beside the
/// database: the install interlock's marker.
#[cfg(target_os = "linux")]
fn install_claim(database: &Path) -> PathBuf {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let claim = suffixed(database, ".install-claim.json");
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&claim)
        .unwrap()
        .write_all(br#"{"schema":"vlite.tenant-seed-install-claim/1"}"#)
        .unwrap();
    claim
}

/// A seed install replay's interlock: the shared lock on the claim.
#[cfg(target_os = "linux")]
fn replay_interlock(claim: &Path) -> std::fs::File {
    let marker = std::fs::File::open(claim).unwrap();
    marker.try_lock_shared().unwrap();
    marker
}

/// Whether a seed install replay could take its interlock now.
#[cfg(target_os = "linux")]
fn replay_admitted(claim: &Path) -> bool {
    std::fs::File::open(claim)
        .unwrap()
        .try_lock_shared()
        .is_ok()
}

/// The observed overlap: a seed install replay verifying the installed
/// database (its interlock and a read of the file) when a manual run starts.
/// The run waits for it, boundedly, and then refuses busy with nothing
/// changed; one released while it waits lets it proceed, and it then holds
/// the interlock across its inspection, compaction and moves. Abort takes it
/// the same way.
#[cfg(target_os = "linux")]
#[test]
fn maintenance_waits_out_a_seed_install_replay_and_excludes_it_while_moving() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let claim = install_claim(&database);
    let claimed = std::fs::read(&claim).unwrap();
    let source = sha(&database).unwrap().unwrap();
    freeze(&env).unwrap();
    let marker = replay_interlock(&claim);
    let reading = crate::Database::open_read_only(&database).unwrap();
    let error = run(&env, &database, None).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_busy", "{error}");
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    assert!(!original(&database).exists());

    let probes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (meta, at, seen) = (env.meta.clone(), claim.clone(), probes.clone());
    env.meta
        .hook(Op::Put, &format!("maintenance/{OP}"), move || {
            seen.lock().unwrap().push(replay_admitted(&at));
            // Next: the handoff, after the candidate is installed.
            meta.hook(Op::Put, "authority.json", move || {
                seen.lock().unwrap().push(replay_admitted(&at));
            });
        });
    drop(reading);
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(marker);
    });
    let report = run(&env, &database, None).unwrap();
    release.join().unwrap();
    assert_eq!(report["journal"]["step"], "ready");
    assert_eq!(*probes.lock().unwrap(), [false, false]);
    assert!(replay_admitted(&claim), "released on return");
    assert_eq!(sha(&original(&database)).unwrap().unwrap(), source);
    let built = sha(&database).unwrap().unwrap();

    let marker = replay_interlock(&claim);
    let error = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_busy", "{error}");
    assert_eq!(sha(&database).unwrap().unwrap(), built);
    drop(marker);
    let report = cmd(&env, "abort", &["--database", db_arg(&database)]).unwrap();
    assert_eq!(report["journal"]["step"], "aborted");
    assert_eq!(sha(&database).unwrap().unwrap(), source);
    assert_eq!(std::fs::read(&claim).unwrap(), claimed);
}

/// A marker that is not a private single-link regular file is never
/// followed, locked or changed: the run refuses with nothing changed.
#[cfg(target_os = "linux")]
#[test]
fn an_unsafe_install_marker_refuses_maintenance_unfollowed_and_unchanged() {
    use std::os::unix::fs::PermissionsExt;
    for kind in ["symlink", "hard link", "shared mode", "directory"] {
        let (env, store, owner) = setup_ha();
        let database = serving_writer(&env, &store, &owner);
        let elsewhere = env.dir.path().join("elsewhere.json");
        std::fs::write(&elsewhere, b"{}").unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
        let claim = suffixed(&database, ".install-claim.json");
        match kind {
            "symlink" => std::os::unix::fs::symlink(&elsewhere, &claim).unwrap(),
            "hard link" => std::fs::hard_link(&elsewhere, &claim).unwrap(),
            "shared mode" => {
                std::fs::write(&claim, b"{}").unwrap();
                std::fs::set_permissions(&claim, std::fs::Permissions::from_mode(0o644)).unwrap();
            }
            _ => std::fs::create_dir(&claim).unwrap(),
        }
        let source = sha(&database).unwrap().unwrap();
        freeze(&env).unwrap();
        let error = run(&env, &database, None).unwrap_err();
        assert_eq!(
            code(&error),
            "maintenance_state_conflict",
            "{kind}: {error}"
        );
        assert_eq!(
            cmd(&env, "status", &[]).unwrap()["journal"]["step"],
            "frozen",
            "{kind}"
        );
        assert_eq!(sha(&database).unwrap().unwrap(), source, "{kind}");
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"{}", "{kind}");
    }
}

/// A scheduled execution behind a replay refuses busy (it never waits on
/// the writer while holding the interlock) and the next one resumes; an
/// error after the moves releases the interlock too.
#[cfg(target_os = "linux")]
#[test]
fn a_scheduled_run_behind_a_seed_install_replay_refuses_then_resumes() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let claim = install_claim(&database);
    let options = schedule_options(&database, None);
    let marker = replay_interlock(&claim);
    let error = tick(&env, &options, NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_busy", "{error}");
    assert_eq!(pointer(&env).unwrap().operation_id.len(), 32);
    drop(marker);
    env.meta
        .fault(Op::Put, "authority.json", Fault::Refuse, 0, 1);
    tick(&env, &options, NOON + 6 * 3_600_000).unwrap_err();
    assert!(replay_admitted(&claim), "released on the error");
    let ready = tick(&env, &options, NOON + 6 * 3_600_000).unwrap();
    assert_eq!(ready["scheduled"], "resumed");
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");
}

/// Holds a replay on `claim` until `maintenance` opens the marker to wait
/// for it, applies `change` meanwhile, then releases the replay.
#[cfg(target_os = "linux")]
fn while_waiting(
    claim: &Path,
    maintenance: impl FnOnce() -> Result<Value, String> + Send,
    change: impl FnOnce(),
) -> Result<Value, String> {
    let marker = replay_interlock(claim);
    let path = std::fs::canonicalize(claim).unwrap();
    let opened = || {
        let fds = std::fs::read_dir("/proc/self/fd").unwrap();
        let on = fds.filter(|fd| {
            std::fs::read_link(fd.as_ref().unwrap().path()).ok() == Some(path.clone())
        });
        on.count() > 1
    };
    std::thread::scope(|scope| {
        let waiting = scope.spawn(maintenance);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !opened() {
            assert!(
                !waiting.is_finished(),
                "maintenance returned without waiting"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "maintenance never waited"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        change();
        drop(marker);
        waiting.join().unwrap()
    })
}

/// Maintenance decides on the handoff it finds once it holds the interlock,
/// not the one it saw before waiting out a replay: an abort whose Ready
/// handoff a successor consumed meanwhile refuses with the serving candidate
/// in place, and a run whose handoff was discarded moves nothing.
#[cfg(target_os = "linux")]
#[test]
fn maintenance_decides_on_the_handoff_it_holds_after_waiting_out_a_replay() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let claim = install_claim(&database);
    let source = sha(&database).unwrap().unwrap();
    freeze(&env).unwrap();
    run(&env, &database, None).unwrap();
    let mut serving = None;
    let error = while_waiting(
        &claim,
        || cmd(&env, "abort", &["--database", db_arg(&database)]),
        || {
            start_writer(&env, &database);
            serving = sha(&database).unwrap();
        },
    )
    .unwrap_err();
    assert_eq!(code(&error), "maintenance_already_consumed", "{error}");
    assert_eq!(sha(&database).unwrap(), serving);
    assert_eq!(sha(&original(&database)).unwrap().unwrap(), source);

    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let claim = install_claim(&database);
    freeze(&env).unwrap();
    let lineage = store.read().unwrap().record.lineage;
    let (source, built, candidate) = journal_installing(&env, &database, &lineage);
    let discard = ["--acknowledge-unarchived-loss", "discard"];
    let error = while_waiting(
        &claim,
        || run(&env, &database, None),
        || assert!(cmd(&env, "discard", &discard).is_ok()),
    )
    .unwrap_err();
    assert_eq!(code(&error), "maintenance_not_frozen", "{error}");
    assert_eq!(sha(&database).unwrap().unwrap(), source.sha256);
    assert!(!original(&database).exists());
    assert_eq!(sha(&candidate).unwrap().unwrap(), built.sha256);
}

#[test]
fn a_work_directory_overlapping_the_database_refuses_and_keeps_it() {
    let (env, store, owner) = setup_ha();
    let source = serving_writer(&env, &store, &owner);
    let work = env.dir.path().join("acceptance-overlap");
    std::fs::create_dir(&work).unwrap();
    let database = work.join("writer.vlite");
    std::fs::rename(source, &database).unwrap();
    let before = std::fs::read(&database).unwrap();
    freeze(&env).unwrap();
    // The database's own directory, an alias of it and a further ancestor
    // all contain it.
    let alias = work.join("..").join("acceptance-overlap");
    for dir in [work.clone(), alias, env.dir.path().to_path_buf()] {
        let args = [
            "--database",
            db_arg(&database),
            "--writer-stopped",
            "confirmed",
            "--work-dir",
            dir.to_str().unwrap(),
        ];
        let error = cmd(&env, "run", &args).unwrap_err();
        assert!(error.starts_with("invalid_arguments"), "{error}");
        assert_eq!(std::fs::read(&database).unwrap(), before);
    }
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
}

#[test]
fn an_existing_unowned_work_directory_is_refused_and_left_intact() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let work = env.dir.path().join("someone-elses");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join("keep.txt"), b"mine").unwrap();
    let before = std::fs::read(&database).unwrap();
    freeze(&env).unwrap();
    let args = [
        "--database",
        db_arg(&database),
        "--writer-stopped",
        "confirmed",
        "--work-dir",
        work.to_str().unwrap(),
    ];
    let error = cmd(&env, "run", &args).unwrap_err();
    assert!(error.starts_with("maintenance_work_dir_unowned"), "{error}");
    assert_eq!(std::fs::read(work.join("keep.txt")).unwrap(), b"mine");
    assert_eq!(std::fs::read(&database).unwrap(), before);
}

#[test]
fn status_before_freeze_reports_the_authority_without_a_journal() {
    let (env, store, owner) = setup_ha();
    let _database = serving_writer(&env, &store, &owner);
    let before = store.read().unwrap().record;
    let result = cmd(&env, "status", &[]).unwrap();
    assert!(result["journal"].is_null(), "{result}");
    assert_eq!(result["authority"]["epoch"], before.epoch);
    assert_eq!(result["authority"]["revision"], before.revision);
    assert_eq!(store.read().unwrap().record, before);
}

const KEY: [u8; 32] = [7; 32];

/// An encrypted HA writer whose archived base holds rows 1..=4 plus deleted
/// garbage, stopped after one unarchived write (99).
struct Encrypted {
    ha: crate::server::backup_policy::tests::Env,
    _dir: tempfile::TempDir,
    target: PathBuf,
    database: PathBuf,
    key_file: PathBuf,
}

fn encrypted_writer() -> Encrypted {
    encrypted_fixture(true)
}

fn encrypted_fixture(unarchived: bool) -> Encrypted {
    use crate::server::backup_policy::{
        Handle,
        tests::{archiving, encrypted_ha},
    };
    let key = crate::EncryptionKey::from_bytes(KEY);
    let (ha, _) = encrypted_ha(&key, archiving());
    {
        let mut guard = ha.service.database.write().unwrap();
        let db = guard.as_mut().unwrap();
        let payload = vec![b'x'; 4096];
        for id in 100..=140 {
            db.put(id, &[1.0, 2.0, 3.0], &payload).unwrap();
        }
        for id in 100..=140 {
            db.delete(id).unwrap();
        }
    }
    ha.runtime.run_now(&Handle::new(&ha.service)).unwrap();
    {
        let mut guard = ha.service.database.write().unwrap();
        let mut db = guard.take().unwrap();
        if unarchived {
            db.put(99, &[1.0, 2.0, 3.0], b"unarchived").unwrap();
        }
        db.close().unwrap();
    }
    encrypted_files(ha)
}

fn encrypted_files(ha: crate::server::backup_policy::tests::Env) -> Encrypted {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    std::fs::write(
        &target,
        br#"{"account":"vlitebackup","container":"vlite-data","coordination_container":"vlite-meta","prefix":"vlite/prod/"}"#,
    )
    .unwrap();
    let key_file = dir.path().join("database.key");
    std::fs::write(&key_file, KEY).unwrap();
    Encrypted {
        database: ha.root.join("live.vlite"),
        ha,
        _dir: dir,
        target,
        key_file,
    }
}

fn encrypted_authority(e: &Encrypted, key: Option<crate::EncryptionKey>) -> WriterAuthority {
    let prefix = || "vlite/prod/".to_string();
    let mut authority = WriterAuthority {
        store: AuthorityStore::new(e.ha.meta.clone(), prefix()),
        sets: crate::server::cloud_backup::Sets::new(
            e.ha.meta.clone(),
            e.ha.data.clone(),
            false,
            prefix(),
        ),
        target: serde_json::from_slice(&std::fs::read(&e.target).unwrap()).unwrap(),
        prepared: None,
        policy: None,
        image: None,
        memory_bindings: false,
        binding: None,
        capacity_file: None,
        encryption_key: None,
    };
    authority.set_encryption_key(key);
    authority
}

fn enc_cmd(e: &Encrypted, verb: &str, extra: &[&str], key_env: KeyEnv) -> Result<Value, String> {
    let mut args: Vec<OsString> = vec![verb.into()];
    args.push("--target-file".into());
    args.push(e.target.clone().into_os_string());
    args.push("--operation-id".into());
    args.push(OP.into());
    args.extend(extra.iter().map(OsString::from));
    maintenance_command_with(
        &args,
        key_env,
        |_, _| Ok(encrypted_authority(e, None)),
        || NOON,
    )
}

fn enc_freeze(e: &Encrypted) {
    let record = encrypted_authority(e, None).store.read().unwrap().record;
    let epoch = record.epoch.to_string();
    let args = [
        "--expected-epoch",
        &epoch,
        "--expected-revision",
        &record.revision,
    ];
    enc_cmd(e, "freeze", &args, KeyEnv::default()).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn measure_image_rehearses_the_encrypted_head_without_claiming_or_installing() {
    let e = encrypted_writer();
    let authority = encrypted_authority(&e, None);
    let before = authority.store.read().unwrap();
    let head = before.record.head.as_ref().unwrap();
    let plan = authority.sets.restore_plan(head).unwrap();
    let names = e.ha.meta.names();
    let scratch = tempfile::tempdir().unwrap();
    let measure = |revision: &str, budget: u64, env| {
        let args = [
            "measure-image",
            "--target-file",
            db_arg(&e.target),
            "--work-dir",
            db_arg(scratch.path()),
            "--expected-epoch",
            "1",
            "--expected-revision",
            revision,
            "--scratch-bytes",
            &budget.to_string(),
        ]
        .map(OsString::from);
        let result = maintenance_command_with(
            &args,
            env,
            |_, _| Ok(encrypted_authority(&e, None)),
            || NOON,
        );
        assert_eq!(authority.store.read().unwrap(), before);
        assert_eq!(e.ha.meta.names(), names);
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
        result
    };
    let budget = plan.needed() + plan.database + plan.segments;
    let revision = &before.record.revision;
    let measured = measure(revision, budget, hex_env(&KEY)).unwrap();
    assert_eq!(measured["schema"], "vlite.encrypted-image-exercise/1");
    assert_eq!(measured["qualified"], false);
    assert_eq!(measured["source"], "head");
    assert_eq!(measured["sequence"], head.sequence);
    assert_eq!(measured["manifest_sha256"], head.manifest_sha256);
    assert_eq!(
        measured["authority_etag_sha256"],
        sha_hex(before.etag.as_bytes())
    );
    assert_eq!(measured["required_scratch_bytes"], budget);
    assert_eq!(measured["scratch_limit_bytes"], budget);
    assert_eq!(measured["restored_bytes"], plan.database);
    assert_eq!(measured["spool_bytes"], plan.database);
    let timeline = measured["resource_samples"]
        .as_array()
        .expect("phase observations");
    assert_eq!(
        timeline.iter().map(|s| &s["phase"]).collect::<Vec<_>>(),
        [
            "pinned",
            "fetched",
            "replayed",
            "restored",
            "first_spool",
            "retained_pair"
        ]
    );
    let mut elapsed = 0;
    for point in timeline {
        let now = point["elapsed_us"].as_u64().unwrap();
        assert!(now >= elapsed);
        elapsed = now;
        assert!(point["rss_bytes"].as_u64().unwrap() > 0);
        assert!(point["hwm_bytes"].as_u64().unwrap() > 0);
        assert!(point.get("cgroup").is_some());
    }
    assert!(elapsed > 0);
    assert_eq!(
        timeline[0]["scratch_used_inodes"], 1,
        "empty pinned directory"
    );
    assert_eq!(timeline[1]["scratch_used_inodes"], 2, "downloaded database");
    assert_eq!(timeline[2]["scratch_used_inodes"], 2, "replayed database");
    assert!(timeline[1]["scratch_used_bytes"].as_u64().unwrap() > 0);
    for point in &timeline[..3] {
        assert!(
            point["available_bytes"].as_u64().unwrap()
                >= crate::server::cloud_backup::RESTORE_SPACE_MARGIN
        );
        assert!(point["available_inodes"].as_u64().unwrap() >= 2);
    }
    assert_eq!(
        measured["platform"]["binary_sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(measured["samples"][2]["files"], 3);
    let allocated = |index: usize| {
        measured["samples"][index]["allocated_bytes"]
            .as_u64()
            .unwrap()
    };
    assert!(allocated(0) > 0 && allocated(1) > allocated(0) && allocated(2) > allocated(1));
    for (index, sample) in measured["samples"].as_array().unwrap().iter().enumerate() {
        for field in [
            "scratch_used_bytes",
            "scratch_used_inodes",
            "available_bytes",
            "available_inodes",
        ] {
            assert_eq!(timeline[index + 3][field], sample[field], "{field}");
        }
        let used = sample["scratch_used_bytes"].as_u64().unwrap();
        let remaining = 2 - index as u64;
        assert_eq!(sample["scratch_used_inodes"], index + 2);
        assert!(allocated(index) <= used);
        assert!(used + remaining * plan.database <= budget);
        assert!(
            sample["available_bytes"].as_u64().unwrap()
                >= remaining * plan.database + crate::server::cloud_backup::RESTORE_SPACE_MARGIN
        );
        assert!(sample["available_inodes"].as_u64().unwrap() >= remaining);
    }
    assert!(
        measure(revision, budget, KeyEnv::default())
            .unwrap_err()
            .starts_with("invalid_arguments:")
    );
    assert!(measure(revision, budget, hex_env(&[8; 32])).is_err());
    crate::server::ops::SPOOL_FAULT.with(|fault| fault.set(Some(std::io::ErrorKind::StorageFull)));
    assert!(
        measure(revision, budget, hex_env(&KEY))
            .unwrap_err()
            .starts_with("writer_image_space_insufficient:")
    );
    e.ha.meta
        .fault(Op::Put, "reader-pins/", Fault::Refuse, 0, 1);
    assert!(
        measure(revision, budget - 1, hex_env(&KEY))
            .unwrap_err()
            .starts_with("writer_image_space_insufficient:")
    );
    // The budget refusal happened before the first pin attempt.
    assert!(measure(revision, budget, hex_env(&KEY)).is_err());
    assert!(
        measure(OP, budget, hex_env(&KEY))
            .unwrap_err()
            .starts_with("writer_authority_conflict:")
    );
    let meta = e.ha.meta.clone();
    e.ha.data.hook(Op::Get, "/objects/", move || {
        let owner = "vlite/prod/owner.json";
        meta.set_raw(owner, &meta.raw(owner).unwrap());
    });
    assert!(
        measure(revision, budget, hex_env(&KEY))
            .unwrap_err()
            .starts_with("writer_authority_conflict:")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn measure_image_checks_checkpoint_replacement_before_pinning_or_downloading() {
    use crate::server::{
        backup_policy::{
            Handle,
            tests::{archiving, encrypted_ha},
        },
        writer_authority::image::capacity,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    let key = crate::EncryptionKey::from_bytes(KEY);
    let (ha, store) = encrypted_ha(&key, archiving());
    let handle = Handle::new(&ha.service);
    ha.runtime.run_now(&handle).unwrap();
    let baseline = store.read().unwrap().record.head.unwrap();
    ha.service
        .database
        .write()
        .unwrap()
        .as_mut()
        .unwrap()
        .put(5, &[1.0, 2.0, 3.0], b"checkpoint")
        .unwrap();
    ha.runtime.archive_now(&handle).unwrap();
    let e = encrypted_files(ha);
    let before = store.read().unwrap();
    let head = before.record.head.as_ref().unwrap();
    assert_eq!(head.set_id, baseline.set_id);
    let plan = encrypted_authority(&e, None)
        .sets
        .restore_plan_with_key(head, Some(&key))
        .unwrap();
    assert!(plan.segments > 0);
    let names = e.ha.meta.names();
    let scratch = tempfile::tempdir().unwrap();
    let file = e._dir.path().join("capacity.json");
    let policy = e._dir.path().join("policy.json");
    let growth = 1 << 20;
    let mut document = json!({
        "schema":"vlite.writer-image-capacity/1", "writer_profile":"disposable-v1",
        "measurement_profile_id":"checkpoint", "measurement_sha256":"a".repeat(64),
        "platform":capacity::observe_platform(scratch.path()).unwrap(),
        "budget_bytes":128 << 20, "overhead_bytes":2 << 20, "free_reserve_bytes":1 << 20,
        "restore_envelope":{
            "max_database_bytes":plan.database + plan.segments,
            "max_bundle_bytes":crate::server::recovery_bundle::MAX_BYTES,
            "max_replay_segment_bytes":plan.segments, "max_restored_bytes":plan.database + plan.segments,
            "additional_peak_bytes":80 << 20, "additional_peak_inodes":16
        }
    });
    let mut proposed = json!({
        "target":encrypted_authority(&e, None).target,"enabled":true,"drill_every":0,
        "archive":{"enabled":true,"interval_secs":60},
        "disposable_writer":{"max_unarchived_commits":8,"max_unarchived_bytes":growth}
    });
    let measure = |doc: &Value, policy_doc: &Value, extra: &[&str]| {
        std::fs::write(&file, doc.to_string()).unwrap();
        std::fs::write(&policy, policy_doc.to_string()).unwrap();
        let mut args = [
            "measure-image",
            "--target-file",
            db_arg(&e.target),
            "--work-dir",
            db_arg(scratch.path()),
            "--expected-epoch",
            "1",
            "--expected-revision",
            &before.record.revision,
            "--scratch-bytes",
            "134217728",
        ]
        .map(OsString::from)
        .to_vec();
        args.extend(extra.iter().map(OsString::from));
        let result = maintenance_command_with(
            &args,
            hex_env(&KEY),
            |_, _| Ok(encrypted_authority(&e, None)),
            || NOON,
        );
        assert_eq!(store.read().unwrap(), before);
        assert_eq!(e.ha.meta.names(), names);
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
        result
    };
    let flags = [
        "--writer-image-capacity-file",
        db_arg(&file),
        "--archive-policy-file",
        db_arg(&policy),
    ];
    for half in flags.chunks(2) {
        assert_eq!(
            code(&measure(&document, &proposed, half).unwrap_err()),
            "invalid_arguments"
        );
    }
    let result = measure(&document, &proposed, &flags).unwrap();
    assert_eq!(result["qualified"], false);
    assert!(result["writer_profile"].is_null());
    assert_eq!(result["segment_bytes"], plan.segments);
    assert_eq!(result["sequence"], head.sequence);
    assert!(result["restored_bytes"].as_u64().unwrap() > plan.database);
    assert!(result.get("capacity_trial").is_none());
    let checked = &result["replacement_check"];
    assert_eq!(
        checked["capacity_file_sha256"],
        sha_hex(document.to_string().as_bytes())
    );
    assert_eq!(checked["growth_bytes"], growth);
    let required = checked["restart_budget_bytes"].as_u64().unwrap();
    document["budget_bytes"] = json!(required);
    measure(&document, &proposed, &flags).unwrap();

    // The checkpoint index is also a content-addressed object. Only the
    // baseline's chain digest names the database download.
    let payload = format!("/objects/{}", baseline.chain_sha256);
    let downloaded = std::sync::Arc::new(AtomicBool::new(false));
    let seen = downloaded.clone();
    e.ha.data.hook(Op::Get, &payload, move || {
        seen.store(true, Ordering::SeqCst)
    });
    e.ha.meta
        .fault(Op::Put, "reader-pins/", Fault::Refuse, 0, 1);
    let refuse = |doc: &Value, policy: &Value, expected| {
        let error = measure(doc, policy, &flags).unwrap_err();
        assert_eq!(code(&error), expected, "{error}");
    };
    let mut bad = document.clone();
    bad["budget_bytes"] = json!(required - 1);
    refuse(&bad, &proposed, "writer_image_space_insufficient");
    bad = document.clone();
    bad["restore_envelope"]["max_replay_segment_bytes"] = json!(plan.segments - 1);
    refuse(&bad, &proposed, "writer_image_space_insufficient");
    bad = document.clone();
    bad["platform"]["binary_sha256"] = json!("0".repeat(64));
    refuse(&bad, &proposed, "writer_image_capacity_invalid");
    bad = document.clone();
    bad["free_reserve_bytes"] = json!(u64::MAX);
    refuse(&bad, &proposed, "writer_image_space_insufficient");
    bad = document.clone();
    bad["restore_envelope"]["additional_peak_inodes"] = json!(u64::MAX);
    refuse(&bad, &proposed, "writer_image_space_insufficient");
    refuse(&json!({}), &proposed, "writer_image_capacity_invalid");
    let mut wrong = proposed.clone();
    wrong["target"]["prefix"] = json!("vlite/other/");
    refuse(&document, &wrong, "writer_authority_target_mismatch");
    wrong = proposed.clone();
    wrong["disposable_writer"]["max_unarchived_bytes"] = json!(0);
    refuse(&document, &wrong, "invalid_arguments");
    refuse(&document, &proposed, "cloud_store_failed");
    assert!(!downloaded.load(Ordering::SeqCst));
    measure(&document, &proposed, &flags).unwrap();
    assert!(downloaded.load(Ordering::SeqCst));
    proposed
        .as_object_mut()
        .unwrap()
        .remove("disposable_writer");
    refuse(&document, &proposed, "invalid_arguments");
}

#[cfg(target_os = "linux")]
#[test]
fn measure_image_refuses_changed_authority_unmeasurable_space_and_unreleased_pins() {
    use crate::server::writer_authority::image;
    let e = encrypted_writer();
    let authority = encrypted_authority(&e, None);
    let before = authority.store.read().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let connected = std::cell::Cell::new(false);
    let measure = || {
        let args = [
            "measure-image",
            "--target-file",
            db_arg(&e.target),
            "--work-dir",
            db_arg(scratch.path()),
            "--expected-epoch",
            "1",
            "--expected-revision",
            &before.record.revision,
            "--scratch-bytes",
            "134217728",
        ]
        .map(OsString::from);
        maintenance_command_with(
            &args,
            hex_env(&KEY),
            |_, _| {
                connected.set(true);
                Ok(encrypted_authority(&e, None))
            },
            || NOON,
        )
        .unwrap_err()
    };
    let existing = scratch.path().join("keep");
    std::fs::write(&existing, b"mine").unwrap();
    assert!(measure().starts_with("invalid_arguments:"));
    assert!(!connected.get(), "reject invalid scratch before connecting");
    assert_eq!(std::fs::read(&existing).unwrap(), b"mine");
    std::fs::remove_file(existing).unwrap();
    image::inject_free_bytes(scratch.path(), None);
    assert!(measure().starts_with("writer_image_space_insufficient:"));
    image::inject_free_bytes(scratch.path(), Some(u64::MAX));
    let exercise_dir = || {
        let work = scratch.path().to_owned();
        move || {
            std::fs::read_dir(work)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path()
        }
    };
    for measurement in [
        None,
        Some(image::capacity::Measured {
            used: 134217728,
            available_bytes: 1 << 30,
            available_inodes: 10,
        }),
    ] {
        let dir = exercise_dir();
        e.ha.meta.hook(Op::Put, "reader-pins/", move || {
            image::capacity::inject_measurement(&dir(), measurement);
        });
        assert!(measure().starts_with("writer_image_space_insufficient:"));
        assert!(authority.sets.reader_pins().unwrap().is_empty());
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    }
    // The probe fits. During the download the remaining copies cease to
    // fit the local budget, free space or inode count, respectively.
    for (used, available_bytes, available_inodes) in [
        (134217727, 1 << 30, 10),
        (u64::MAX, 1 << 30, 10),
        (0, 1, 10),
        (0, 1 << 30, 1),
    ] {
        let dir = exercise_dir();
        e.ha.data.hook(Op::Get, "/objects/", move || {
            image::capacity::inject_measurement(
                &dir(),
                Some(image::capacity::Measured {
                    used,
                    available_bytes,
                    available_inodes,
                }),
            );
        });
        assert!(measure().starts_with("writer_image_space_insufficient:"));
        assert_eq!(authority.store.read().unwrap(), before);
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
        assert!(authority.sets.reader_pins().unwrap().is_empty());
    }
    let meta = e.ha.meta.clone();
    e.ha.data.hook(Op::Get, "/objects/", move || {
        let name = "vlite/prod/authority.json";
        meta.set_raw(name, &meta.raw(name).unwrap());
    });
    assert!(measure().starts_with("writer_authority_conflict:"));
    let changed = authority.store.read().unwrap();
    assert_eq!(before.record, changed.record);
    assert_ne!(before.etag, changed.etag);
    let pins = || {
        e.ha.meta
            .names()
            .into_iter()
            .filter(|n| n.contains("/reader-pins/"))
            .count()
    };
    assert_eq!(pins(), 0);
    e.ha.meta
        .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
    assert!(measure().starts_with("maintenance_pin_release_failed:"));
    assert_eq!(pins(), 1);
    assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
    assert_eq!(authority.store.read().unwrap(), changed);
}

#[cfg(unix)]
#[test]
fn recover_claim_requires_stopped_authenticated_exact_successor_and_fences_late_publication() {
    use crate::server::backup_policy::Handle;
    let e = encrypted_fixture(false);
    let db = &e.database;
    let key = crate::EncryptionKey::from_bytes(KEY);
    let store = encrypted_authority(&e, None).store;
    let before = store.read().unwrap();
    let job = Job {
        log: Log::new(&store, OP),
        store,
        op: OP.into(),
        key: Some(key.clone()),
    };
    assert_eq!(
        code(&job.freeze(1, &before.record.revision, Some(0)).unwrap_err()),
        "maintenance_cut_pending"
    );
    let requested = job.store.read().unwrap();
    let (_, owner) = e.ha.service.writer_fence.authority().unwrap();
    let source = facts(db, &before.record.lineage, Some(&key)).unwrap();
    job.store
        .seal_cut(
            &requested,
            owner,
            OP,
            &source.sha256,
            source.bytes,
            source.sequence,
        )
        .unwrap();
    enc_run(&e, hex_env(&KEY), &[]).unwrap();
    let ready = job.store.read().unwrap();
    let (stale, claimed) = job.store.claim_maintenance(&ready, OP, NOON).unwrap();
    let recovery = |epoch: &str, revision: &str, stopped: &str, env| {
        enc_cmd(
            &e,
            "recover-claim",
            &[
                "--database",
                db_arg(db),
                "--writer-stopped",
                stopped,
                "--expected-epoch",
                epoch,
                "--expected-revision",
                revision,
            ],
            env,
        )
    };
    let revision = &claimed.record.revision;
    assert!(job.finalize(db).is_err());
    assert!(original(db).exists());
    assert!(recovery("2", revision, "no", hex_env(&KEY)).is_err());
    assert!(recovery("1", revision, "confirmed", hex_env(&KEY)).is_err());
    assert!(recovery("2", &ready.record.revision, "confirmed", hex_env(&KEY)).is_err());
    assert!(recovery("2", revision, "confirmed", KeyEnv::default()).is_err());
    assert!(recovery("2", revision, "confirmed", hex_env(&[8; 32])).is_err());
    let retry = || recovery("2", revision, "confirmed", hex_env(&KEY));
    #[cfg(target_os = "linux")]
    let marker = install_claim(db);
    #[cfg(target_os = "linux")]
    {
        let _replay = replay_interlock(&marker);
        assert_eq!(code(&retry().unwrap_err()), "maintenance_database_busy");
    }
    let active = crate::Database::open_encrypted(db, &key).unwrap();
    assert!(retry().is_err());
    active.close().unwrap();
    let candidate = std::fs::read(db).unwrap();
    std::fs::copy(original(db), db).unwrap();
    assert!(
        retry().is_err(),
        "same lineage and sequence, different ciphertext"
    );
    std::fs::write(db, &candidate).unwrap();
    assert_eq!(job.store.read().unwrap(), claimed);
    let guards = super::super::Guards::of(&job.store);
    let tenant = "a".repeat(32);
    guards.hold(&tenant, OP).unwrap();
    assert_eq!(code(&retry().unwrap_err()), "lifecycle_reserved");
    guards.release(&tenant, OP).unwrap();
    let held = job.store.read().unwrap();
    assert_ne!(held.etag, claimed.etag);
    assert_eq!(held.record, claimed.record);
    let pinned = db.to_path_buf();
    let rival = encrypted_authority(&e, None).store;
    e.ha.meta.hook(Op::Put, "authority.json", move || {
        assert!(!writer_released(&pinned).unwrap());
        #[cfg(target_os = "linux")]
        assert!(!replay_admitted(&marker));
        rival.barrier().unwrap();
    });
    assert!(retry().is_err());
    let raced = job.store.read().unwrap();
    assert_ne!(raced.etag, held.etag);
    assert_eq!(raced.record, held.record);
    e.ha.meta
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert!(retry().is_err());
    assert_eq!(job.store.read().unwrap(), raced);
    e.ha.meta
        .fault(Op::Put, "authority.json", Fault::After, 0, 1);
    retry().unwrap();
    let reissued = job.store.read().unwrap();
    assert_eq!(reissued.record.maintenance, ready.record.maintenance);
    assert_eq!(reissued.record.planned, ready.record.planned);
    assert!(reissued.record.writer_id.is_none());
    assert!(job.store.verify_writer(&stale).is_err());
    assert!(retry().is_err());
    assert!(job.finalize(db).is_err());
    assert!(original(db).exists());
    let mut authority = encrypted_authority(&e, Some(key.clone()));
    authority.prepare_database(db).unwrap().unwrap();
    let replacement = crate::server::Service::try_new_with_encryption_key(
        crate::Database::open_encrypted(db, &key).unwrap(),
        key,
    )
    .unwrap()
    .with_serve_mode(crate::server::ServeMode::Writer)
    .unwrap()
    .with_writer_authority(authority)
    .unwrap();
    assert!(replacement.writer_fence.verify_before_commit().is_err());
    replacement
        .ops
        .configure(
            None,
            Some(db.clone()),
            None,
            &crate::server::ops::Schedule::default(),
        )
        .unwrap();
    e.ha.runtime.run_now(&Handle::new(&replacement)).unwrap();
    let published = job.store.read().unwrap();
    let head = published.record.head.as_ref().unwrap();
    drop(replacement);
    let recover_published =
        || recovery("2", &published.record.revision, "confirmed", hex_env(&KEY));
    e.ha.data
        .fault(Op::Get, "manifest.json", Fault::Refuse, 0, 1);
    assert!(recover_published().is_err());
    assert_eq!(job.store.read().unwrap(), published);
    assert!(original(db).exists());
    let replacement_log = Log::new(&job.store, OP);
    e.ha.data.hook(Op::Get, "manifest.json", move || {
        let (mut journal, etag) = replacement_log.read().unwrap().unwrap();
        replacement_log.write(&mut journal, Some(&etag)).unwrap();
    });
    assert_eq!(
        code(&recover_published().unwrap_err()),
        "maintenance_state_conflict"
    );
    assert_eq!(job.store.read().unwrap(), published);
    assert!(original(db).exists());
    let path = db.to_path_buf();
    e.ha.data.hook(Op::Get, "manifest.json", move || {
        let replacement = path.with_extension("other");
        std::fs::copy(&path, &replacement).unwrap();
        std::fs::rename(replacement, path).unwrap();
    });
    assert_eq!(
        code(&recover_published().unwrap_err()),
        "maintenance_state_conflict"
    );
    assert_eq!(job.store.read().unwrap(), published);
    let path = db.to_path_buf();
    e.ha.data.hook(Op::Get, "manifest.json", move || {
        let mut image = std::fs::read(&path).unwrap();
        *image.last_mut().unwrap() ^= 1;
        std::fs::write(path, image).unwrap();
    });
    assert_eq!(
        code(&recover_published().unwrap_err()),
        "maintenance_state_conflict"
    );
    assert_eq!(job.store.read().unwrap(), published);
    std::fs::write(db, &candidate).unwrap();
    recover_published().unwrap();
    let transferred = job.store.read().unwrap();
    assert_eq!(transferred.record.base.as_ref(), Some(head));
    assert_eq!(transferred.record.epoch, 3);
    assert!(transferred.record.writer_id.is_none());
    assert!(transferred.record.planned.is_none());
    assert!(recover_published().is_err());
    assert_eq!(std::fs::read(db).unwrap(), candidate);
    assert!(original(db).exists());
    job.finalize(db).unwrap();
    assert!(!original(db).exists());
}

#[test]
fn legacy_pointer_without_a_journal_does_not_count_as_maintenance() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    schedule_op(&env);
    let retry = tick(&env, &options, NOON + 1).unwrap();
    assert_eq!(retry["journal"]["step"], "ready");
    assert_ne!(pointer(&env).unwrap().operation_id, OP);
}

#[test]
fn planned_schedule_retries_a_racing_archive_with_a_fresh_operation() {
    use crate::server::backup_policy::{
        Handle,
        tests::{archiving, encrypted_ha},
    };
    let key = crate::EncryptionKey::from_bytes(KEY);
    let (env, store) = encrypted_ha(&key, archiving());
    let handle = Handle::new(&env.service);
    env.runtime.run_now(&handle).unwrap();
    let mut options = schedule_options(&env.root.join("live.vlite"), None);
    options.sealed = true;
    options.key = Some(key);
    let tick = || {
        scheduled(
            AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
            &options,
            &|| NOON,
        )
    };
    env.meta
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert!(tick().is_err());
    let before = store.read().unwrap();
    env.runtime.run_now(&handle).unwrap();
    let after = store.read().unwrap();
    assert_ne!(before.record.head, after.record.head);
    let abandoned = tick().unwrap();
    assert_eq!(abandoned["stage"], "abandoned");
    assert_eq!(store.read().unwrap(), after);
    assert_eq!(code(&tick().unwrap_err()), "maintenance_cut_pending");
    let requested = store.read().unwrap();
    let op = requested.record.planned.as_ref().unwrap().operation_id();
    assert_ne!(abandoned["operation_id"], op);
    env.runtime.run_now(&handle).unwrap();
    let advanced = store.read().unwrap();
    assert_ne!(advanced.record.revision, requested.record.revision);
    assert_eq!(code(&tick().unwrap_err()), "maintenance_cut_pending");
    assert_eq!(store.read().unwrap(), advanced);
}

#[test]
fn cancelling_an_unconfirmed_request_retires_both_etag_and_revision() {
    let (env, store, owner) = setup_ha();
    let _db = serving_writer(&env, &store, &owner);
    let job = job(&env);
    let before = store.read().unwrap();
    let epoch = before.record.epoch;
    let revision = &before.record.revision;
    env.meta
        .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
    assert!(job.freeze(epoch, revision, Some(0)).is_err());
    assert_eq!(store.read().unwrap(), before);
    env.meta
        .fault(Op::Put, "authority.json", Fault::After, 0, 1);
    env.meta.fault(Op::Put, "maintenance/", Fault::Refuse, 0, 1);
    assert_eq!(
        code(&job.discard().unwrap_err()),
        "maintenance_journal_unavailable"
    );
    let after = store.read().unwrap();
    assert_ne!(after.record.revision, *revision);
    assert_eq!(after.record.writer_id, before.record.writer_id);
    assert_eq!(after.record.head, before.record.head);
    assert!(store.request_cut(&before, OP).is_err());
    assert!(job.freeze(epoch, revision, Some(0)).is_err());
    assert_eq!(job.discard().unwrap()["journal"]["step"], "discarded");
    assert_eq!(store.read().unwrap(), after);
}

#[test]
fn planned_journal_requires_a_present_valid_revision_or_legacy_omission() {
    let (env, _, _) = setup_ha();
    let mut value = serde_json::to_value(job(&env).begin(1, None).unwrap()).unwrap();
    assert!(value.get("cut_revision").is_none());
    for invalid in [Value::Null, json!(false), json!(""), json!("A".repeat(32))] {
        value["cut_revision"] = invalid;
        assert!(serde_json::from_value::<Journal>(value.clone()).is_err());
    }
}

#[test]
fn schedule_never_points_at_an_unwritten_journal() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    let before = store.read().unwrap();
    env.meta.fault(Op::Put, "maintenance/", Fault::Refuse, 1, 1);
    assert!(tick(&env, &options, NOON).is_err());
    assert_eq!(store.read().unwrap(), before);
    assert!(pointer(&env).is_none());
    let retry = tick(&env, &options, NOON + 1).unwrap();
    assert_eq!(retry["journal"]["step"], "ready");
}

#[test]
fn planned_schedule_abandons_an_obsolete_intent_without_reopening_a_cancelled_request() {
    let e = encrypted_writer();
    let store = || encrypted_authority(&e, None).store;
    let mut options = schedule_options(&e.database, None);
    options.sealed = true;
    options.key = Some(crate::EncryptionKey::from_bytes(KEY));
    let error = scheduled(store(), &options, &|| NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_cut_pending");
    let current = store().read().unwrap();
    let op = current.record.planned.as_ref().unwrap().operation_id();
    let cancelled = store().cancel_cut(&current, op).unwrap();
    // The cancellation CAS succeeded but the journal write was lost.
    let resumed = scheduled(store(), &options, &|| NOON + 1).unwrap();
    assert_eq!(resumed["stage"], "abandoned");
    assert_eq!(resumed["journal"]["step"], "discarded");
    assert_eq!(store().read().unwrap(), cancelled);
}

#[test]
fn a_stale_scheduled_drive_cannot_discard_a_newer_journal() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let options = schedule_options(&database, None);
    let op = crashed_before_freeze(&env, store.read().unwrap().record.epoch + 1);
    let job = Job {
        log: Log::new(&store, &op),
        store: attached(&env).store,
        op,
        key: None,
    };
    let (stale, _) = job.journal().unwrap();
    tick(&env, &options, NOON).unwrap();
    start_writer(&env, &database);
    job.finalize(&database).unwrap();
    let finalized = job.journal().unwrap();
    assert_eq!(finalized.0.step, Step::Finalized);
    assert!(drive(&job, stale, &options, "resumed").is_err());
    assert_eq!(job.journal().unwrap(), finalized);
}

#[test]
fn planned_schedule_never_downgrades_on_retry_and_can_be_cancelled_before_sealing() {
    let e = encrypted_writer();
    let store = || encrypted_authority(&e, None).store;
    let mut options = schedule_options(&e.database, None);
    options.sealed = true;
    options.key = Some(crate::EncryptionKey::from_bytes(KEY));
    let original = std::fs::read(&e.database).unwrap();
    let before = store().read().unwrap();
    let error = scheduled(store(), &options, &|| NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_cut_pending");
    let requested = store().read().unwrap();
    let op = requested
        .record
        .planned
        .as_ref()
        .unwrap()
        .operation_id()
        .to_owned();
    assert_eq!(requested.record.epoch, before.record.epoch);
    assert_eq!(requested.record.writer_id, before.record.writer_id);
    assert!(requested.record.maintenance.is_none());
    options.sealed = false;
    let error = scheduled(store(), &options, &|| NOON + 1).unwrap_err();
    assert_eq!(code(&error), "maintenance_cut_pending");
    assert_eq!(store().read().unwrap(), requested);
    let job = Job {
        log: Log::new(&store(), &op),
        store: store(),
        op,
        key: None,
    };
    assert!(
        job.freeze(before.record.epoch, &before.record.revision, None)
            .is_err()
    );
    assert!(
        job.run(&e.database, &e._dir.path().join("work"), None)
            .is_err()
    );
    job.discard().unwrap();
    assert!(store().read().unwrap().record.planned.is_none());
    assert!(
        job.freeze(before.record.epoch, &before.record.revision, Some(0))
            .is_err()
    );
    assert_eq!(std::fs::read(&e.database).unwrap(), original);
}

#[tokio::test]
async fn planned_cut_freezes_only_the_drained_encrypted_database_and_blocks_both_writers() {
    use crate::server::admin;
    use crate::server::backup_policy::{
        Handle,
        tests::{archiving, encrypted_ha},
    };
    let key = crate::EncryptionKey::from_bytes(KEY);
    let (env, store) = encrypted_ha(&key, archiving());
    let service = &env.service;
    let fence = &service.writer_fence;
    // The binary configures a router clone, then monitors the original service.
    let router = |writer: &crate::server::Service| {
        let options = admin::ServerOptions {
            database_path: Some(env.root.join("live.vlite")),
            ..Default::default()
        };
        let control = admin::load_control(&options).unwrap();
        assert!(control.cloud.set(env.runtime.clone()).is_ok());
        admin::configured_with_control(writer.clone(), options, Some(control)).unwrap()
    };
    env.runtime
        .configure(archiving(), &Handle::new(service), admin::now_ms() as u64)
        .unwrap();
    let _router = router(service);
    service.initialize_archive_base().await;
    let before = store.read().unwrap();
    assert!(before.record.head.is_some());
    service
        .run_mutation(0, |db| Ok(db.put(99, &[0.5, 0.25, 1.0], b"last")?))
        .await
        .unwrap();
    let op = OP.to_string();
    let job = Job {
        log: Log::new(&store, OP),
        store,
        op,
        key: Some(key.clone()),
    };
    let pending = job.freeze(1, &before.record.revision, Some(0)).unwrap_err();
    assert_eq!(code(&pending), "maintenance_cut_pending");
    let requested = job.status().unwrap();
    assert_eq!(
        requested["authority"]["planned"],
        json!({"state":"requested","operation_id":OP})
    );
    assert!(
        !requested
            .to_string()
            .contains(before.record.writer_id.as_ref().unwrap())
    );
    assert!(
        service
            .run_mutation(0, |db| Ok(db.delete(99)?))
            .await
            .is_err()
    );
    assert!(fence.archive_authorized().is_ok());
    let held = service.workers.clone().try_acquire_owned().unwrap();
    assert!(service.advance_planned_cut(Duration::ZERO).await.is_err());
    assert!(job.store.read().unwrap().record.sealed_cut().is_none());
    drop(held);
    service
        .advance_planned_cut(Duration::from_secs(5))
        .await
        .unwrap();
    let frozen = job.store.read().unwrap();
    let cut = frozen.record.sealed_cut().unwrap();
    let report = job.status().unwrap();
    assert_eq!(report["authority"]["planned"]["cut"]["operation_id"], OP);
    assert!(!report.to_string().contains(&cut.writer_id));
    assert_eq!(cut.head.sequence, before.record.head.unwrap().sequence + 1);
    assert_eq!(
        cut.head.chain_sha256,
        service
            .database
            .read()
            .unwrap()
            .as_ref()
            .unwrap()
            .maintenance_image()
            .unwrap()
            .0
    );
    assert!(fence.verify_before_commit().is_err());
    job.freeze(1, &before.record.revision, Some(0)).unwrap();
    let db = env.root.join("live.vlite");
    service.ops.shutdown();
    service
        .database
        .write()
        .unwrap()
        .take()
        .unwrap()
        .close()
        .unwrap();
    job.abort(&db).unwrap();
    let ready = job.store.read().unwrap();
    #[cfg(unix)]
    let ready = {
        let (_, crashed) = job.store.claim_maintenance(&ready, OP, NOON).unwrap();
        let sets = crate::server::cloud_backup::Sets::new(
            env.meta.clone(),
            env.data.clone(),
            false,
            "vlite/prod/".into(),
        );
        job.recover_claim(&db, 2, &crashed.record.revision, &sets, NOON)
            .unwrap();
        let reissued = job.store.read().unwrap();
        assert_eq!(reissued.record.maintenance, ready.record.maintenance);
        assert_eq!(reissued.record.planned, ready.record.planned);
        reissued
    };
    let (claim, claimed) = job.store.claim_maintenance(&ready, OP, NOON).unwrap();
    let status = job.status().unwrap();
    assert_eq!(
        status["authority"]["planned"],
        report["authority"]["planned"]
    );
    assert!(!status.to_string().contains(&cut.writer_id));
    assert!(
        !status
            .to_string()
            .contains(claimed.record.writer_id.as_ref().unwrap())
    );
    let next_fence = crate::server::writer_fence::WriterFence::new(
        AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
        claim,
    );
    for state in [
        super::super::State::Recovering,
        super::super::State::Serving,
    ] {
        next_fence.transition(state).unwrap();
    }
    assert!(next_fence.verify_before_commit().is_err());
    assert!(job.finalize(&db).is_err());
    let next = crate::server::Service::try_new_with_encryption_key(
        crate::Database::open_encrypted(&db, &key).unwrap(),
        key,
    )
    .unwrap()
    .with_serve_mode(crate::server::ServeMode::Writer)
    .unwrap()
    .with_writer_fence(next_fence)
    .unwrap();
    let _next_router = router(&next);
    next.advance_planned_cut(Duration::from_secs(5))
        .await
        .unwrap();
    assert!(job.store.read().unwrap().record.planned.is_none());
    assert!(job.status().unwrap()["authority"].get("planned").is_none());
    next.writer_fence.verify_before_commit().unwrap();
    job.finalize(&db).unwrap();
    next.ops.shutdown();
}

fn enc_step(e: &Encrypted) -> Value {
    enc_cmd(e, "status", &[], KeyEnv::default()).unwrap()["journal"]["step"].clone()
}

fn enc_run(e: &Encrypted, key_env: KeyEnv, extra: &[&str]) -> Result<Value, String> {
    let mut args = vec![
        "--database",
        db_arg(&e.database),
        "--writer-stopped",
        "confirmed",
    ];
    args.extend(extra);
    enc_cmd(e, "run", &args, key_env)
}
fn run_keyed(env: &Env, database: &Path, key_env: KeyEnv, extra: &[&str]) -> Result<Value, String> {
    let mut args = vec![
        "--database",
        db_arg(database),
        "--writer-stopped",
        "confirmed",
    ];
    args.extend(extra);
    cmd_keyed(env, "run", &args, key_env)
}

fn hex_env(key: &[u8; 32]) -> KeyEnv {
    KeyEnv {
        hex: Some(
            key.iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
                .into(),
        ),
        ..KeyEnv::default()
    }
}

#[test]
fn an_encrypted_database_compacts_with_its_key_and_keeps_its_encryption() {
    let e = encrypted_writer();
    let database = e.database.clone();
    let key = crate::EncryptionKey::from_bytes(KEY);
    let admin = e.ha.root.join("admin");
    std::fs::create_dir_all(admin.join("keys")).unwrap();
    std::fs::write(admin.join("accounts.json"), b"{\"accounts\":[]}").unwrap();
    let admin_before = admin_digest(&admin).unwrap();
    let detail = crate::maintenance::inspect_detail_with_key(&database, &key).unwrap();
    let key_id = crate::Database::open_read_only_encrypted(&database, &key)
        .unwrap()
        .encryption_key_id();
    assert!(key_id.is_some());
    let before = std::fs::metadata(&database).unwrap().len();
    let source = std::fs::read(&database).unwrap();
    enc_freeze(&e);
    // Without a key, or with a wrong one, the source cannot be read: the
    // job stays frozen and builds nothing.
    let wrong = e.ha.root.join("wrong.key");
    std::fs::write(&wrong, [8u8; 32]).unwrap();
    let candidate = suffixed(&database, &format!(".maintenance-{OP}"));
    for (case, key_env, extra) in [
        ("missing", KeyEnv::default(), vec![]),
        (
            "wrong file",
            KeyEnv::default(),
            vec!["--encryption-key-file", wrong.to_str().unwrap()],
        ),
        ("wrong hex", hex_env(&[8; 32]), vec![]),
    ] {
        let error = enc_run(&e, key_env, &extra).unwrap_err();
        assert_eq!(
            code(&error),
            "maintenance_database_invalid",
            "{case}: {error}"
        );
        assert_eq!(enc_step(&e), "frozen", "{case}");
        assert!(!candidate.join("candidate.vlite").exists(), "{case}");
        assert_eq!(std::fs::read(&database).unwrap(), source, "{case}");
    }
    let report = enc_run(
        &e,
        KeyEnv::default(),
        &[
            "--encryption-key-file",
            e.key_file.to_str().unwrap(),
            "--admin-dir",
            admin.to_str().unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(report["journal"]["step"], "ready", "{report}");
    assert_eq!(report["journal"]["outcome"], "compacted");
    // A restarted writer consumes the handoff only with its startup key.
    for absent_or_wrong in [None, Some(crate::EncryptionKey::from_bytes([8; 32]))] {
        let error = encrypted_authority(&e, absent_or_wrong)
            .prepare_database(&database)
            .unwrap_err();
        assert!(error.starts_with("writer_"), "{error}");
    }
    let mut authority = encrypted_authority(&e, Some(key.clone()));
    authority.prepare_database(&database).unwrap().unwrap();
    let service = crate::server::Service::try_new_with_encryption_key(
        crate::Database::open_encrypted(&database, &key).unwrap(),
        key.clone(),
    )
    .unwrap()
    .with_serve_mode(crate::server::ServeMode::Writer)
    .unwrap()
    .with_writer_authority(authority)
    .unwrap();
    assert!(service.writer_fence.needs_fresh_base());
    drop(service);
    let done = enc_cmd(
        &e,
        "finalize",
        &["--database", db_arg(&database)],
        KeyEnv::default(),
    )
    .unwrap();
    assert_eq!(done["journal"]["step"], "finalized", "{done}");
    assert!(std::fs::metadata(&database).unwrap().len() < before);
    assert_eq!(admin_digest(&admin).unwrap(), admin_before);
    let after = crate::maintenance::inspect_detail_with_key(&database, &key).unwrap();
    assert_eq!(after.lineage, detail.lineage);
    let db = crate::Database::open_read_only_encrypted(&database, &key).unwrap();
    assert_eq!(db.encryption_key_id(), key_id);
    assert_eq!(db.get(99).unwrap().unwrap().payload, b"unarchived");
    assert!(db.get(4).unwrap().is_some() && db.get(100).unwrap().is_none());
    db.close().unwrap();
    assert!(crate::Database::open_read_only(&database).is_err());
}

#[test]
fn abort_authenticates_the_preserved_original_before_removing_an_encrypted_candidate() {
    let e = encrypted_writer();
    enc_freeze(&e);
    enc_run(&e, hex_env(&KEY), &[]).unwrap();
    let saved = original(&e.database);
    let source = sha(&saved).unwrap().unwrap();
    let candidate = sha(&e.database).unwrap().unwrap();
    let status = || enc_cmd(&e, "status", &[], KeyEnv::default()).unwrap();
    let ready = status();
    let args = ["--database", db_arg(&e.database)];
    for key in [KeyEnv::default(), hex_env(&[8; 32])] {
        let error = enc_cmd(&e, "abort", &args, key).unwrap_err();
        assert_eq!(code(&error), "maintenance_database_invalid", "{error}");
        assert_eq!(sha(&e.database).unwrap().as_ref(), Some(&candidate));
        assert_eq!(sha(&saved).unwrap().as_ref(), Some(&source));
        assert_eq!(status(), ready);
    }
    let report = enc_cmd(&e, "abort", &args, hex_env(&KEY)).unwrap();
    assert_eq!(report["journal"]["outcome"], "original");
    assert_eq!(sha(&e.database).unwrap(), Some(source));
    assert!(!saved.exists());
}

#[test]
fn abort_reads_an_encrypted_source_only_with_its_key() {
    let e = encrypted_writer();
    let source = std::fs::read(&e.database).unwrap();
    enc_freeze(&e);
    let args = ["--database", db_arg(&e.database)];
    let error = enc_cmd(&e, "abort", &args, KeyEnv::default()).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_invalid", "{error}");
    let report = enc_cmd(&e, "abort", &args, hex_env(&KEY)).unwrap();
    assert_eq!(report["journal"]["outcome"], "original", "{report}");
    assert_eq!(std::fs::read(&e.database).unwrap(), source);
}
#[test]
fn a_key_for_a_plaintext_database_is_refused() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let source = std::fs::read(&database).unwrap();
    freeze(&env).unwrap();
    let error = run_keyed(&env, &database, hex_env(&KEY), &[]).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_invalid", "{error}");
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
    assert_eq!(std::fs::read(&database).unwrap(), source);
}
#[test]
fn scheduled_compacts_an_encrypted_database_with_its_key() {
    let e = encrypted_writer();
    let key = crate::EncryptionKey::from_bytes(KEY);
    let lineage = crate::maintenance::inspect_detail_with_key(&e.database, &key)
        .unwrap()
        .lineage;
    let before = std::fs::metadata(&e.database).unwrap().len();
    let source = std::fs::read(&e.database).unwrap();
    let store = || encrypted_authority(&e, None).store;
    // Keyless, the scheduled run freezes but cannot read the source.
    let keyless = schedule_options(&e.database, None);
    let error = scheduled(store(), &keyless, &|| NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_database_invalid", "{error}");
    assert_eq!(std::fs::read(&e.database).unwrap(), source);
    // The keyed execution resumes the same operation and installs.
    let options = ScheduleOptions {
        key: Some(key.clone()),
        ..schedule_options(&e.database, None)
    };
    let ready = scheduled(store(), &options, &|| NOON + 60_000).unwrap();
    assert_eq!(ready["stage"], "awaiting_writer", "{ready}");
    let mut authority = encrypted_authority(&e, Some(key.clone()));
    authority.prepare_database(&e.database).unwrap().unwrap();
    let service = crate::server::Service::try_new_with_encryption_key(
        crate::Database::open_encrypted(&e.database, &key).unwrap(),
        key.clone(),
    )
    .unwrap()
    .with_serve_mode(crate::server::ServeMode::Writer)
    .unwrap()
    .with_writer_authority(authority)
    .unwrap();
    drop(service);
    let done = scheduled(store(), &options, &|| NOON + 120_000).unwrap();
    assert_eq!(done["stage"], "finalized", "{done}");
    assert!(std::fs::metadata(&e.database).unwrap().len() < before);
    let after = crate::maintenance::inspect_detail_with_key(&e.database, &key).unwrap();
    assert_eq!(after.lineage, lineage);
    assert!(crate::Database::open_read_only(&e.database).is_err());
}
#[test]
fn encryption_key_sources_are_exclusive_and_limited_to_reading_verbs() {
    let (env, store, owner) = setup_ha();
    let database = serving_writer(&env, &store, &owner);
    let key_file = env.dir.path().join("database.key");
    std::fs::write(&key_file, KEY).unwrap();
    let file_flag = ["--encryption-key-file", key_file.to_str().unwrap()];
    for verb in ["freeze", "discard", "finalize", "status"] {
        let error = cmd(&env, verb, &file_flag).unwrap_err();
        assert_eq!(code(&error), "invalid_arguments", "{verb}: {error}");
    }
    freeze(&env).unwrap();
    let both = KeyEnv {
        passphrase: Some("passphrase".into()),
        ..hex_env(&KEY)
    };
    for (case, key_env, extra) in [
        ("file and hex", hex_env(&KEY), &file_flag[..]),
        ("passphrase and hex", both, &[][..]),
    ] {
        let error = run_keyed(&env, &database, key_env, extra).unwrap_err();
        assert!(
            error.contains("select only one encryption key source"),
            "{case}: {error}"
        );
    }
    for bad in ["07", &"g".repeat(64), &"0".repeat(66)] {
        let key_env = KeyEnv {
            hex: Some(bad.into()),
            ..KeyEnv::default()
        };
        let error = run_keyed(&env, &database, key_env, &[]).unwrap_err();
        assert!(error.contains("exactly 64 hexadecimal"), "{error}");
        assert!(
            !error.contains(bad) || bad.len() < 3,
            "key material is not echoed"
        );
    }
    // The job never started compacting.
    assert_eq!(
        cmd(&env, "status", &[]).unwrap()["journal"]["step"],
        "frozen"
    );
}

#[test]
fn key_files_and_passphrases_parse_like_server_startup() {
    let dir = tempfile::tempdir().unwrap();
    let raw = dir.path().join("raw");
    std::fs::write(&raw, KEY).unwrap();
    let phrase = dir.path().join("phrase");
    std::fs::write(&phrase, b"correct horse\r\n").unwrap();
    let empty = dir.path().join("empty");
    std::fs::write(&empty, b"\n").unwrap();
    assert!(encryption_key(None, KeyEnv::default()).unwrap().is_none());
    assert!(
        encryption_key(Some(raw.into()), KeyEnv::default())
            .unwrap()
            .is_some()
    );
    assert!(
        encryption_key(Some(phrase.into()), KeyEnv::default())
            .unwrap()
            .is_some()
    );
    let env = KeyEnv {
        passphrase: Some("correct horse".into()),
        ..KeyEnv::default()
    };
    assert!(encryption_key(None, env).unwrap().is_some());
    let error = encryption_key(Some(empty.into()), KeyEnv::default()).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    let error =
        encryption_key(Some(dir.path().join("absent").into()), KeyEnv::default()).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
}

#[test]
fn image_samples_report_no_inodes_for_injected_readings_and_keep_injected_failures() {
    use super::measure_image::{Scratch, sample};
    use crate::server::writer_authority::image::capacity;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("image"), b"x").unwrap();
    let scratch = Scratch {
        dir: dir.path(),
        budget: 1 << 30,
        payload: 0,
        candidate: None,
    };
    capacity::inject_measurement(
        dir.path(),
        Some(capacity::Measured {
            used: 1 << 20,
            available_bytes: 1 << 30,
            available_inodes: 10,
        }),
    );
    let reading = sample(&scratch, "restored", 1, 1).unwrap();
    assert_eq!(reading["files"], 1);
    assert_eq!(reading["scratch_used_bytes"], 1 << 20);
    // An injected reading has no walk, so no inode count is invented.
    assert!(
        reading
            .as_object()
            .unwrap()
            .contains_key("scratch_used_inodes")
    );
    assert_eq!(reading["scratch_used_inodes"], Value::Null);
    capacity::inject_measurement(dir.path(), None);
    let error = sample(&scratch, "restored", 1, 1).unwrap_err();
    assert!(
        error.starts_with("writer_image_space_insufficient:"),
        "{error}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn native_image_samples_count_distinct_inodes_and_refuse_aliased_spools() {
    use super::measure_image::{Scratch, sample};
    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("image");
    let spool = dir.path().join("spool");
    std::fs::write(&image, vec![1; 4096]).unwrap();
    let scratch = Scratch {
        dir: dir.path(),
        budget: 1 << 40,
        payload: 0,
        candidate: None,
    };
    let reading = sample(&scratch, "restored", 1, 4096).unwrap();
    assert_eq!(reading["scratch_used_inodes"], 2, "root and image");
    std::fs::hard_link(&image, &spool).unwrap();
    let error = sample(&scratch, "first_spool", 2, 4096).unwrap_err();
    assert!(
        error.starts_with("writer_authority_base_mismatch:"),
        "{error}"
    );
    assert!(error.contains("distinct inodes"), "{error}");
    std::fs::remove_file(&spool).unwrap();
    std::fs::write(&spool, vec![1; 4096]).unwrap();
    let reading = sample(&scratch, "first_spool", 2, 4096).unwrap();
    assert_eq!(reading["scratch_used_inodes"], 3);
}
