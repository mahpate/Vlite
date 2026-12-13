use super::*;
use crate::server::{
    cloud_backup::fake::{Fault, Op},
    cloud_recovery::tests::{Env, setup_ha},
    writer_authority::tests::{OP, attached, enroll, serving_writer},
};

/// 12:00 UTC on some day.
const NOON: u64 = 12 * 3_600_000;

fn cmd(env: &Env, verb: &str, extra: &[&str]) -> Result<Value, String> {
    let mut args: Vec<OsString> = vec![verb.into()];
    args.push("--target-file".into());
    args.push(env.dir.path().join("target.json").into_os_string());
    args.push("--operation-id".into());
    args.push(OP.into());
    args.extend(extra.iter().map(OsString::from));
    maintenance_command_with(&args, |_, _| Ok(attached(env)), || NOON)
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
    let source = facts(&database, &lineage).unwrap();
    let candidate = work.join("candidate.vlite");
    std::fs::create_dir_all(&work).unwrap();
    crate::maintenance::compact_identity_preserving(
        &database,
        work.join("staging"),
        &candidate,
        true,
    )
    .unwrap();
    let built = facts(&candidate, &lineage).unwrap();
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
    let source = facts(database, lineage).unwrap();
    let candidate = work.join("candidate.vlite");
    std::fs::create_dir_all(&work).unwrap();
    crate::maintenance::compact_identity_preserving(
        database,
        work.join("staging"),
        &candidate,
        true,
    )
    .unwrap();
    let built = facts(&candidate, lineage).unwrap();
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
    journal.source = Some(facts(&database, &store.read().unwrap().record.lineage).unwrap());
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
    let error = maintenance_command_with(&args, |_, _| Ok(attached(&env)), || NOON).unwrap_err();
    assert_eq!(code(&error), "invalid_arguments", "{error}");
    args[4] = OP.into();
    args[0] = "compact".into();
    let error = maintenance_command_with(&args, |_, _| Ok(attached(&env)), || NOON).unwrap_err();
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
    let error = maintenance_command_with(&args, |_, _| Ok(attached(&env)), || NOON).unwrap_err();
    assert_eq!(code(&error), "maintenance_state_conflict", "{error}");
    args.extend(["--operation-id".into(), OP.into()]);
    let error = maintenance_command_with(&args, |_, _| Ok(attached(&env)), || NOON).unwrap_err();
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
