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
