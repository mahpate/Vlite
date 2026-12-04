use super::super::bootstrap_tests::Env;
use super::*;

const TENANT: &str = "11111111111111111111111111111111";
const TARGET: &[u8] =
    br#"{"account":"account","container":"data","coordination_container":"meta","prefix":"seed/"}"#;

fn run(env: &Env) -> Result<serde_json::Value> {
    approved_publish(
        &env.input(),
        &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
        TARGET,
    )
}

fn load(env: &Env) -> Result<VerifiedSeedAbsent> {
    let input = env.input();
    let lineage = match input.authority.read() {
        Ok(observed) => observed.record.lineage,
        Err(crate::server::authority::AuthorityError::Missing) => "0000000000000001".into(),
        Err(error) => panic!("unexpected authority read: {error:?}"),
    };
    load_with(env, TENANT, "installation", "scope", &lineage, TARGET)
}

fn load_with(
    env: &Env,
    tenant: &str,
    installation: &str,
    scope: &str,
    lineage: &str,
    target_bytes: &[u8],
) -> Result<VerifiedSeedAbsent> {
    let origin = ResolvedSeedOrigin::for_test(Origin {
        sets: env.input().sets,
        tenant,
        installation,
        scope,
        lineage,
        target_bytes,
    });
    load_no_readers_authorization(&origin)
}

fn assert_code<T>(result: Result<T>, code: Code) {
    assert_eq!(result.err(), Some(refused(code)), "expected {code:?}");
}

fn private_staging(env: &Env) -> PathBuf {
    request_staging(env, TARGET)
}

fn request_staging(env: &Env, target_bytes: &[u8]) -> PathBuf {
    let target: Target = serde_json::from_slice(target_bytes).unwrap();
    let input = env.input();
    let request = Request {
        schema: "vlite.seed-absent-request/1".into(),
        tenant_id: TENANT.into(),
        installation_id: input.installation.into(),
        scope_id: input.scope.into(),
        seed_id: input.seed_id.into(),
        seed_configuration_digest: input.config.digest(),
        archive_target: Locator::from(&target),
        archive_target_sha256: sha256_hex(target_bytes),
        no_readers_approval: approval(),
    };
    let digest = sha256_hex(&canonical(&request).unwrap());
    input.staging.join(format!(
        "{}.seed-absent-v1-{}",
        input.seed_id,
        &digest[..32]
    ))
}

fn n5_add_history(env: &Env, history: &str) {
    match history {
        "owner" => env.input().sets.ensure_owner("installation", 1).unwrap(),
        "sets" => env.meta.set_raw(
            "seed/sets/19700101T000000Z-0123456789abcdef/record.json",
            b"history",
        ),
        "tombstones" => env.meta.set_raw(
            "seed/sets/19700101T000000Z-0123456789abcdef/tombstone",
            b"history",
        ),
        "reader-pins" => env.meta.set_raw("seed/reader-pins/prior", b"history"),
        "writer-attempts" => env.meta.set_raw("seed/writer-attempts/prior", b"history"),
        _ => panic!("unknown history fixture"),
    }
}

fn n5_before_authority(new_intent: bool) -> Env {
    use cloud::fake::{Fault, Op};
    let env = Env::new();
    env.meta.fault(
        Op::Put,
        if new_intent {
            "seed-intent.json"
        } else {
            "authority.json"
        },
        Fault::Before,
        0,
        1,
    );
    assert_eq!(
        run(&env),
        Err(AuthorizationError::Pending(Pending::Readback))
    );
    assert_eq!(
        env.meta.raw(&names("seed/", TENANT)[2]).is_none(),
        new_intent
    );
    env
}

fn n5_history_refuses(new_intent: bool) {
    for history in [
        "owner",
        "sets",
        "tombstones",
        "reader-pins",
        "writer-attempts",
    ] {
        let env = n5_before_authority(new_intent);
        n5_add_history(&env, history);
        let before = remote_bytes(&env);
        assert_code(run(&env), Code::LegacyOrigin);
        assert!(matches!(
            env.input().authority.read(),
            Err(crate::server::authority::AuthorityError::Missing)
        ));
        let after = remote_bytes(&env);
        for object in &before {
            assert!(
                after.contains(object),
                "{history}: existing evidence changed"
            );
        }
        assert!(
            after.iter().all(|object| before.contains(object)
                || (new_intent && object.0 == names("seed/", TENANT)[2])),
            "{history}: only intent retention may precede the history refusal"
        );
        assert!(env.data.names().is_empty(), "{history}: no genesis upload");
        assert!(!approved_local_receipt(&env).exists());
        for index in [3, 4] {
            assert!(env.meta.raw(&names("seed/", TENANT)[index]).is_none());
        }
    }
}

#[test]
fn n5_new_intent_rechecks_all_history_before_authority() {
    n5_history_refuses(true);
}

#[test]
fn n5_resume_rechecks_all_history_before_authority() {
    n5_history_refuses(false);
}

#[test]
fn n5_missing_authority_with_empty_history_resumes_both_windows() {
    for new_intent in [false, true] {
        let env = n5_before_authority(new_intent);
        run(&env).unwrap();
        load(&env).unwrap();
        assert_eq!(env.input().authority.read().unwrap().record.epoch, 1);
    }
}

#[test]
fn n5_lost_authority_never_republishes_existing_genesis() {
    let env = Env::new();
    run(&env).unwrap();
    env.meta.remove("seed/authority.json");
    let before = remote_bytes(&env);
    let local = std::fs::read(approved_local_receipt(&env)).unwrap();
    assert_code(run(&env), Code::LegacyOrigin);
    assert_eq!(remote_bytes(&env), before);
    assert_eq!(std::fs::read(approved_local_receipt(&env)).unwrap(), local);
}

#[test]
fn n5_request_digest_keys_staging_and_other_target_rechecks_pristine() {
    use cloud::fake::Op;
    let env = Env::new();
    {
        let _fault = local_fault::arm(local_fault::Site::OwnStagingSync);
        assert_unreadable(run(&env));
    }
    let first = request_staging(&env, TARGET);
    assert!(
        first.is_dir(),
        "S' must be keyed by canonical request bytes"
    );
    let retained = env.meta.raw(&names("seed/", TENANT)[0]).unwrap();
    assert_eq!(
        first.file_name().unwrap().to_str().unwrap(),
        format!(
            "{}.seed-absent-v1-{}",
            env.input().seed_id,
            &sha256_hex(&retained)[..32]
        )
    );
    let other = Env::new();
    let target = br#"{"account":"otheraccount","container":"data","coordination_container":"meta","prefix":"seed/"}"#;
    let second = request_staging(&env, target);
    assert_ne!(first, second, "same tenant, different archive target");
    let memory = other.meta.clone();
    other.meta.hook(Op::Put, "approval-request.json", move || {
        memory.set_raw("seed/writer-attempts/prior", b"history");
    });
    let input = bootstrap::Publish {
        staging: env.dir.path(),
        ..other.input()
    };
    assert_code(
        approved_publish(
            &input,
            &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
            target,
        ),
        Code::LegacyOrigin,
    );
    assert!(first.is_dir());
    assert_eq!(std::fs::read_dir(&first).unwrap().count(), 0);
    assert!(
        !second.exists(),
        "post-request pristine must run before mkdir"
    );
    assert_eq!(std::fs::read_dir(env.dir.path()).unwrap().count(), 1);
    assert!(other.data.names().is_empty());
    assert!(other.meta.raw(&names("seed/", TENANT)[2]).is_none());
    other.meta.remove("seed/writer-attempts/prior");
    approved_publish(
        &input,
        &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
        target,
    )
    .unwrap();
    assert!(second.is_dir());
    assert_eq!(std::fs::read_dir(&first).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(env.dir.path()).unwrap().count(), 2);
}

#[test]
fn n5_legacy_unkeyed_directory_is_preserved_and_refused() {
    for request_present in [false, true] {
        let env = Env::new();
        if request_present {
            let _fault = local_fault::arm(local_fault::Site::OwnStagingSync);
            assert_unreadable(run(&env));
            std::fs::remove_dir(private_staging(&env)).unwrap();
        }
        let legacy = env
            .dir
            .path()
            .join(format!("{}.seed-absent-v1", env.input().seed_id));
        std::fs::create_dir(&legacy).unwrap();
        std::fs::write(legacy.join("preserve"), b"legacy").unwrap();
        let before = remote_bytes(&env);
        assert_code(run(&env), Code::LegacyOrigin);
        assert_eq!(std::fs::read(legacy.join("preserve")).unwrap(), b"legacy");
        assert_eq!(std::fs::read_dir(&legacy).unwrap().count(), 1);
        let after = remote_bytes(&env);
        assert!(after.iter().all(|object| before.contains(object)
            || (request_present && object.0 == names("seed/", TENANT)[0])));
    }
}

#[test]
fn n5_authority_and_history_recheck_read_failures_keep_status_mapping() {
    use cloud::fake::{Fault, Op};
    for new_intent in [false, true] {
        for (op, root) in [
            (Op::Get, "authority.json"),
            (Op::Get, "owner.json"),
            (Op::List, "sets/"),
            (Op::List, "reader-pins/"),
            (Op::List, "writer-attempts/"),
        ] {
            let env = n5_before_authority(new_intent);
            let before = remote_bytes(&env);
            env.meta.fault(op, root, Fault::Before, 0, 1);
            assert_unreadable(run(&env));
            let after = remote_bytes(&env);
            assert!(after.iter().all(|object| before.contains(object)
                || (new_intent && object.0 == names("seed/", TENANT)[2])));
            assert!(env.data.names().is_empty());
            assert!(!approved_local_receipt(&env).exists());
            run(&env).unwrap();
        }
        let env = n5_before_authority(new_intent);
        env.data.fault(Op::List, "sets/", Fault::Before, 0, 1);
        assert_unreadable(run(&env));
        assert!(env.data.names().is_empty());
        run(&env).unwrap();
    }
}

fn approved_local_receipt(env: &Env) -> PathBuf {
    private_staging(env).join(format!("{}.seed-publish-receipt.json", env.input().seed_id))
}

fn remote_bytes(env: &Env) -> Vec<(String, Vec<u8>, String)> {
    [&env.meta, &env.data]
        .into_iter()
        .flat_map(|store| {
            store.names().into_iter().map(|name| {
                let blob = store.get(&name, u64::MAX).unwrap();
                (name, blob.bytes, blob.etag)
            })
        })
        .collect()
}

fn assert_unreadable<T: std::fmt::Debug>(result: Result<T>) {
    assert_eq!(
        result.err(),
        Some(AuthorizationError::Pending(Pending::Unreadable)),
        "local-I/O 503 must remain Pending(Unreadable)"
    );
}

#[test]
fn authority_read_error_unresolved_is_pending() {
    assert_eq!(
        authority_read_error(crate::server::authority::AuthorityError::Unresolved),
        AuthorizationError::Pending(Pending::Unreadable),
        "Unresolved authority read must remain Pending(Unreadable)"
    );
}

#[test]
fn pristine_unsearchable_staging_is_pending() {
    let env = Env::new();
    let _fault = local_fault::arm(local_fault::Site::PristinePresent);
    assert_unreadable(pristine(
        &env.input(),
        &names("seed/", TENANT)[0],
        &"0".repeat(32),
    ));
    assert!(remote_bytes(&env).is_empty());
    pristine(&env.input(), &names("seed/", TENANT)[0], &"0".repeat(32)).unwrap();
}

#[test]
fn private_directory_sync_503_is_pending() {
    let env = Env::new();
    let _fault = local_fault::arm(local_fault::Site::OwnStagingSync);
    assert_unreadable(run(&env));
    assert_eq!(env.meta.names(), vec![names("seed/", TENANT)[0].clone()]);
    assert!(env.data.names().is_empty());
    let request = remote_bytes(&env);
    assert!(private_staging(&env).is_dir());
    assert!(
        !paths(&private_staging(&env), env.input().seed_id)
            .unwrap()
            .0
            .exists()
    );
    assert!(matches!(
        env.input().authority.read(),
        Err(crate::server::authority::AuthorityError::Missing)
    ));
    run(&env).unwrap();
    assert!(remote_bytes(&env).contains(&request[0]));
    load(&env).unwrap();
}

#[test]
fn local_receipt_metadata_503_is_pending() {
    let env = Env::new();
    let _fault = local_fault::arm(local_fault::Site::LocalPresent);
    assert_unreadable(write_local(&env.input(), b"{}"));
    assert!(remote_bytes(&env).is_empty());
    assert!(!local_receipt(&env.input()).exists());
    write_local(&env.input(), b"{}").unwrap();
    assert_eq!(std::fs::read(local_receipt(&env.input())).unwrap(), b"{}");
}

fn local_read_fault(site: local_fault::Site, existing: bool, race: bool) {
    let env = Env::new();
    let path = local_receipt(&env.input());
    if existing {
        std::fs::write(&path, b"{}").unwrap();
    }
    let competitor = path.clone();
    let prepare: Option<Box<dyn FnOnce()>> = race
        .then(|| Box::new(move || std::fs::write(competitor, b"{}").unwrap()) as Box<dyn FnOnce()>);
    let _fault = local_fault::arm_with(site, prepare);
    assert_unreadable(write_local(&env.input(), b"{}"));
    assert!(remote_bytes(&env).is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), b"{}");
    write_local(&env.input(), b"{}").unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"{}");
    assert!(remote_bytes(&env).is_empty());
}

#[test]
fn existing_local_receipt_open_503_is_pending() {
    local_read_fault(local_fault::Site::LocalExistingRead, true, false);
}

#[test]
fn raced_local_receipt_open_503_is_pending() {
    local_read_fault(local_fault::Site::LocalRaceRead, false, true);
}

#[test]
fn new_local_receipt_readback_503_is_pending() {
    local_read_fault(local_fault::Site::LocalReadback, false, false);
}

#[test]
fn local_publication_directory_sync_503_is_pending() {
    local_read_fault(local_fault::Site::LocalSync, false, false);
}

fn retained_seed_fault(site: local_fault::Site) {
    let env = Env::new();
    let published = run(&env).unwrap();
    let remote = remote_bytes(&env);
    let (database, receipt) = paths(&private_staging(&env), env.input().seed_id).unwrap();
    let local_paths = [database, receipt, approved_local_receipt(&env)];
    let local = local_paths
        .each_ref()
        .map(|path| std::fs::read(path).unwrap());
    let _fault = local_fault::arm(site);
    assert_unreadable(run(&env));
    assert_eq!(
        remote_bytes(&env),
        remote,
        "fault must not change remote objects"
    );
    assert_eq!(run(&env).unwrap(), published);
    assert_eq!(
        remote_bytes(&env),
        remote,
        "retry must preserve retained bytes and etags"
    );
    assert_eq!(
        local_paths.map(|path| std::fs::read(path).unwrap()),
        local,
        "fault and retry must preserve all local seed bytes"
    );
}

#[test]
fn private_seed_receipt_metadata_503_is_pending() {
    retained_seed_fault(local_fault::Site::SeedPresent);
}

#[test]
fn private_seed_receipt_precheck_open_503_is_pending() {
    retained_seed_fault(local_fault::Site::SeedPreflightRead);
}

#[test]
fn approved_seed_database_io_503_remains_pending() {
    retained_seed_fault(local_fault::Site::Seed);
}

#[test]
fn retained_engine_receipt_open_503_is_pending() {
    let env = Env::new();
    let _fault = local_fault::arm(local_fault::Site::SeedRead);
    assert_unreadable(run(&env));
    assert_eq!(env.meta.names(), vec![names("seed/", TENANT)[0].clone()]);
    assert!(env.data.names().is_empty());
    assert!(matches!(
        env.input().authority.read(),
        Err(crate::server::authority::AuthorityError::Missing)
    ));
    let request = remote_bytes(&env);
    let (database, receipt) = paths(&private_staging(&env), env.input().seed_id).unwrap();
    let original = [
        std::fs::read(&database).unwrap(),
        std::fs::read(&receipt).unwrap(),
    ];
    assert!(!approved_local_receipt(&env).exists());
    run(&env).unwrap();
    assert!(remote_bytes(&env).contains(&request[0]));
    assert_eq!(std::fs::read(database).unwrap(), original[0]);
    assert_eq!(std::fs::read(receipt).unwrap(), original[1]);
    load(&env).unwrap();
}

#[test]
fn review_racing_legacy_seed_must_not_be_adopted_on_retry() {
    use cloud::fake::Op;
    let env = Env::new();
    let staging = env.dir.path().to_path_buf();
    let seed_id = env.input().seed_id.to_owned();
    let config = env.input().config.clone();
    env.meta.hook(Op::Put, "approval-request.json", move || {
        seed(&staging, &seed_id, &config, None).unwrap();
    });
    let first = run(&env);
    eprintln!("first invocation = {first:?}");
    assert_code(first, Code::LegacyOrigin);
    assert!(env.meta.raw(&names("seed/", TENANT)[0]).is_some());
    let retry = run(&env);
    eprintln!("retry succeeded = {}", retry.is_ok());
    eprintln!("genesis verifier accepted = {}", load(&env).is_ok());
    assert_code(retry, Code::LegacyOrigin);
}

#[test]
fn fix_f1a_refused_race_preserves_legacy_bytes_and_no_authorization() {
    use cloud::fake::Op;
    let env = Env::new();
    let staging = env.dir.path().to_path_buf();
    let seed_id = env.input().seed_id.to_owned();
    let config = env.input().config.clone();
    env.meta.hook(Op::Put, "approval-request.json", move || {
        seed(&staging, &seed_id, &config, None).unwrap();
    });
    assert_code(run(&env), Code::LegacyOrigin);
    let paths = paths(env.dir.path(), env.input().seed_id).unwrap();
    let original = [
        std::fs::read(&paths.0).unwrap(),
        std::fs::read(&paths.1).unwrap(),
    ];
    assert_code(run(&env), Code::LegacyOrigin);
    assert_eq!(std::fs::read(paths.0).unwrap(), original[0]);
    assert_eq!(std::fs::read(paths.1).unwrap(), original[1]);
    assert!(!private_staging(&env).exists());
    for index in [1, 2, 3, 4] {
        assert!(env.meta.raw(&names("seed/", TENANT)[index]).is_none());
    }
    assert!(matches!(
        env.input().authority.read(),
        Err(crate::server::authority::AuthorityError::Missing)
    ));
    assert_code(
        load_with(
            &env,
            TENANT,
            "installation",
            "scope",
            "0000000000000001",
            TARGET,
        ),
        Code::MissingAuthorization,
    );
}

#[test]
fn fix_f1b_late_legacy_seed_and_authority_are_never_adopted() {
    use cloud::fake::Op;
    for authority in [false, true] {
        let env = Env::new();
        let memory = env.meta.clone();
        let captured = std::sync::Arc::new(std::sync::Mutex::new(None));
        let capture = captured.clone();
        let staging = env.dir.path().to_path_buf();
        let seed_id = env.input().seed_id.to_owned();
        let config = env.input().config.clone();
        // The last post-request pristine listing follows the local/authority checks.
        env.meta.hook(Op::Put, "approval-request.json", move || {
            let store = memory.clone();
            memory.hook(Op::List, "seed-origins/v1/", move || {
                let legacy = seed(&staging, &seed_id, &config, None).unwrap();
                let (database, receipt) = paths(&staging, &seed_id).unwrap();
                *capture.lock().unwrap() = Some([
                    std::fs::read(database).unwrap(),
                    std::fs::read(receipt).unwrap(),
                ]);
                if authority {
                    crate::server::authority::AuthorityStore::new(store, "seed/".into())
                        .create_profiled(
                            "installation",
                            "scope",
                            &cloud::lineage_hex(legacy.lineage),
                            Some(crate::server::authority::WriterProfile::DisposableV1),
                        )
                        .unwrap();
                }
            });
        });
        let result = run(&env);
        let legacy_paths = paths(env.dir.path(), env.input().seed_id).unwrap();
        assert!(legacy_paths.0.exists(), "race hook must execute");
        let original = captured.lock().unwrap().take();
        assert!(original.is_some(), "late legacy seed hook must execute");
        let original = original.unwrap();
        let legacy: SeedReceipt = serde_json::from_slice(&original[1]).unwrap();
        if authority {
            assert_code(result, Code::LegacyOrigin);
            assert_eq!(
                env.input().authority.read().unwrap().record.lineage,
                cloud::lineage_hex(legacy.lineage)
            );
            assert!(env.meta.raw(&names("seed/", TENANT)[4]).is_none());
        } else {
            result.unwrap();
            let retained = env.meta.raw(&names("seed/", TENANT)[1]).unwrap();
            assert!(
                private_staging(&env).is_dir(),
                "approved seed must be private"
            );
            assert_eq!(
                retained,
                std::fs::read(
                    paths(&private_staging(&env), env.input().seed_id)
                        .unwrap()
                        .1
                )
                .unwrap()
            );
            let approved: SeedReceipt = serde_json::from_slice(&retained).unwrap();
            assert_ne!(approved.lineage, legacy.lineage);
        }
        assert_eq!(std::fs::read(legacy_paths.0).unwrap(), original[0]);
        assert_eq!(std::fs::read(legacy_paths.1).unwrap(), original[1]);
    }
}

#[test]
fn fix_f1c_private_post_seed_recovery() {
    use cloud::fake::{Fault, Op};
    for fault in [Fault::Before, Fault::After] {
        let env = Env::new();
        env.meta.fault(Op::Put, "seed-receipt.json", fault, 0, 1);
        let first = run(&env);
        assert_eq!(first.is_err(), fault == Fault::Before);
        run(&env).unwrap();
        let private = private_staging(&env);
        let (database, receipt) = paths(&private, env.input().seed_id).unwrap();
        assert!(database.is_file());
        assert!(receipt.is_file());
        assert!(approved_local_receipt(&env).is_file());
        let legacy = paths(env.dir.path(), env.input().seed_id).unwrap();
        assert!(!legacy.0.exists());
        assert!(!legacy.1.exists());
        assert!(!local_receipt(&env.input()).exists());
        load(&env).unwrap();
    }
}

fn reject_private_obstruction(make: impl Fn(&Path)) {
    use cloud::fake::{Fault, Op};
    for request_present in [false, true] {
        let env = Env::new();
        if request_present {
            env.meta
                .fault(Op::Get, "approval-request.json", Fault::Before, 2, 1);
            assert!(run(&env).is_err());
            assert!(env.meta.raw(&names("seed/", TENANT)[0]).is_some());
        }
        let path = private_staging(&env);
        make(&path);
        let before = std::fs::symlink_metadata(&path).unwrap().file_type();
        let bytes = before.is_file().then(|| std::fs::read(&path).unwrap());
        let link = before
            .is_symlink()
            .then(|| std::fs::read_link(&path).unwrap());
        let objects = env.meta.names();
        assert_code(run(&env), Code::LegacyOrigin);
        assert_eq!(env.meta.names(), objects);
        assert_eq!(
            std::fs::symlink_metadata(&path).unwrap().file_type(),
            before
        );
        if let Some(bytes) = bytes {
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        if let Some(link) = link {
            assert_eq!(std::fs::read_link(&path).unwrap(), link);
        }
    }
}

#[test]
fn fix_f1d_private_regular_file_is_preserved() {
    reject_private_obstruction(|path| std::fs::write(path, b"preserve").unwrap());
}

#[cfg(unix)]
#[test]
fn fix_f1d_private_symlink_is_preserved() {
    let target = tempfile::tempdir().unwrap();
    reject_private_obstruction(|path| std::os::unix::fs::symlink(target.path(), path).unwrap());
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
}

#[test]
fn fix_r2_prior_archive_history_refuses_before_request() {
    for history in [
        "legacy",
        "owner",
        "sets",
        "tombstones",
        "reader-pins",
        "writer-attempts",
        "other-origin",
    ] {
        let env = Env::new();
        match history {
            "legacy" => {
                bootstrap::seed_publish(&env.input()).unwrap();
                env.meta.remove("seed/authority.json");
                let (database, receipt) = paths(env.dir.path(), env.input().seed_id).unwrap();
                for path in [database, receipt, local_receipt(&env.input())] {
                    std::fs::remove_file(path).unwrap();
                }
            }
            "owner" => env.input().sets.ensure_owner("installation", 1).unwrap(),
            "sets" => env.meta.set_raw(
                "seed/sets/19700101T000000Z-0123456789abcdef/record.json",
                b"history",
            ),
            "tombstones" => env.meta.set_raw(
                "seed/sets/19700101T000000Z-0123456789abcdef/tombstone",
                b"history",
            ),
            "reader-pins" => env.meta.set_raw("seed/reader-pins/prior", b"history"),
            "writer-attempts" => env.meta.set_raw("seed/writer-attempts/prior", b"history"),
            _ => env.meta.set_raw(
                "seed/seed-origins/v1/22222222222222222222222222222222/approval-request.json",
                b"history",
            ),
        }
        let before = env.meta.names();
        assert_code(run(&env), Code::LegacyOrigin);
        assert_eq!(env.meta.names(), before, "{history}");
        assert!(env.meta.raw(&names("seed/", TENANT)[0]).is_none());
        assert!(!private_staging(&env).exists());
    }
}

#[test]
fn fix_r3_authority_create_unknown_is_pending_and_retryable() {
    use cloud::fake::{Fault, Op};
    for fault in [Fault::Before, Fault::Refuse] {
        let env = Env::new();
        env.meta.fault(Op::Put, "authority.json", fault, 0, 1);
        assert_eq!(
            run(&env),
            Err(AuthorizationError::Pending(Pending::Readback))
        );
        run(&env).unwrap();
        load(&env).unwrap();
    }
}

#[test]
fn fix_r3_unreadable_authority_and_status_mapping() {
    use cloud::fake::{Fault, Op};
    for skip in [0, 1, 2] {
        let env = Env::new();
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, skip, 1);
        assert_eq!(
            run(&env),
            Err(AuthorizationError::Pending(Pending::Unreadable))
        );
    }
    for (status, expected) in [
        (
            StatusCode::SERVICE_UNAVAILABLE,
            AuthorizationError::Pending(Pending::Unreadable),
        ),
        (StatusCode::BAD_GATEWAY, refused(Code::Store)),
        (StatusCode::CONFLICT, refused(Code::Publication)),
    ] {
        assert_eq!(
            publication_error(ApiError::new(status, "guard_or_authority", "unavailable")),
            expected
        );
    }
}

#[test]
fn fix_r5_changed_engine_receipt_refuses_before_publication_receipts() {
    use cloud::fake::Op;
    let env = Env::new();
    let staging = env.dir.path().to_path_buf();
    let private = private_staging(&env);
    let seed_id = env.input().seed_id.to_owned();
    env.meta.hook(Op::Put, "seed-intent.json", move || {
        let directory = if private.is_dir() { private } else { staging };
        let path = paths(&directory, &seed_id).unwrap().1;
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.push(b' ');
        std::fs::write(path, bytes).unwrap();
    });
    assert_code(run(&env), Code::ReceiptBinding);
    assert!(!local_receipt(&env.input()).exists());
    assert!(!approved_local_receipt(&env).exists());
    for index in [3, 4] {
        assert!(env.meta.raw(&names("seed/", TENANT)[index]).is_none());
    }
}

#[test]
fn fix_r5_target_bound_and_reconstructed_config_precede_effects() {
    for oversized in [false, true] {
        let env = Env::new();
        let config = SeedConfig::new(3, Encryption::None, b"{ \"mode\": \"empty\" }").unwrap();
        let mut input = env.input();
        let target = [TARGET, &vec![b' '; MAX_BYTES as usize]].concat();
        if !oversized {
            input.config = &config;
        }
        let result = approved_publish(
            &input,
            &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
            if oversized { &target } else { TARGET },
        );
        assert_code(
            result,
            if oversized {
                Code::Capacity
            } else {
                Code::Configuration
            },
        );
        assert!(env.meta.names().is_empty());
        assert_eq!(std::fs::read_dir(env.dir.path()).unwrap().count(), 0);
    }
}

#[test]
fn b1_explicit_absent_genesis_retains_exact_chain() {
    let env = Env::new();
    let approval = AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap();
    let receipt = approved_publish(&env.input(), &approval, TARGET).unwrap();
    assert_eq!(receipt["schema"], "vlite.tenant-seed-publish-receipt/2");
    let (store, prefix) = env.input().sets.coordination();
    for leaf in [
        "approval-request.json",
        "seed-receipt.json",
        "seed-intent.json",
        "seed-publish-receipt.json",
        "no-readers-authorization.json",
    ] {
        assert!(
            store
                .get(
                    &format!("{prefix}seed-origins/v1/{TENANT}/{leaf}"),
                    MAX_BYTES
                )
                .is_ok()
        );
    }
    let proof = load(&env).unwrap();
    let final_blob = store.get(&proof.reference().name, MAX_BYTES).unwrap();
    assert_eq!(proof.reference().sha256, sha256_hex(&final_blob.bytes));
    assert_eq!(proof.reference().etag, final_blob.etag);
    assert_eq!(proof.tenant(), TENANT);
    let local = std::fs::read(approved_local_receipt(&env)).unwrap();
    let remote = store.get(&names(&prefix, TENANT)[3], MAX_BYTES).unwrap();
    assert_eq!(local, remote.bytes);
    assert_ne!(local.last(), Some(&b'\n'));
    let seed_blob = store.get(&names(&prefix, TENANT)[1], MAX_BYTES).unwrap();
    assert_eq!(seed_blob.bytes.last(), Some(&b'\n'));
    let intent: Intent = decode(
        &store
            .get(&names(&prefix, TENANT)[2], MAX_BYTES)
            .unwrap()
            .bytes,
    )
    .unwrap();
    assert_eq!(intent.seed_receipt.sha256, sha256_hex(&seed_blob.bytes));
    assert_ne!(
        intent.seed_receipt.sha256,
        sha256_hex(seed_blob.bytes.strip_suffix(b"\n").unwrap())
    );
}

#[test]
fn b1_cli_approval_pair_is_explicit_versioned_and_seed_only() {
    assert!(AbsentSeedApproval::new(TENANT.into(), "absent-v1").is_ok());
    for version in ["", "ABSENT-v1", "absent-v2", "absent"] {
        assert!(AbsentSeedApproval::new(TENANT.into(), version).is_err());
    }
    for tenant in ["", "111", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"] {
        assert!(AbsentSeedApproval::new(tenant.into(), "absent-v1").is_err());
    }
}

#[test]
fn b1_archive_listing_ignores_seed_origins_subtree() {
    use crate::server::cloud_backup::Cond;
    let env = Env::new();
    let (store, prefix) = env.input().sets.coordination();
    let before = env.input().sets.list().unwrap();
    store
        .put(
            &format!("{prefix}seed-origins/v1/{TENANT}/unknown"),
            b"not a set",
            Cond::Create,
        )
        .unwrap();
    let after = env.input().sets.list().unwrap();
    assert_eq!(before.sets.len(), after.sets.len());
    assert_eq!(before.tombstoned, after.tombstoned);
    assert!(env.input().sets.reader_pins().unwrap().is_empty());
}

#[test]
fn b1_legacy_seed_bytes_unchanged_and_not_authorized() {
    let env = Env::new();
    let receipt = bootstrap::seed_publish(&env.input()).unwrap();
    assert_eq!(receipt.schema, "vlite.tenant-seed-publish-receipt/1");
    let mut expected = serde_json::to_vec(&receipt).unwrap();
    expected.push(b'\n');
    assert_eq!(
        std::fs::read(local_receipt(&env.input())).unwrap(),
        expected
    );
    assert!(
        !env.meta
            .names()
            .iter()
            .any(|name| name.contains("seed-origins"))
    );
    assert_code(load(&env), Code::MissingAuthorization);
}

#[test]
fn b1_no_retroactive_approval_on_existing_artifacts_or_authority() {
    for artifact in ["database", "receipt", "publication", "authority"] {
        let env = Env::new();
        let input = env.input();
        let path = match artifact {
            "database" => paths(input.staging, input.seed_id).unwrap().0,
            "receipt" => paths(input.staging, input.seed_id).unwrap().1,
            _ => local_receipt(&input),
        };
        if artifact == "authority" {
            input
                .authority
                .create_profiled("installation", "scope", "0000000000000001", None)
                .unwrap();
        } else {
            std::fs::write(&path, b"preserve").unwrap();
        }
        let before = env.meta.names();
        assert_code(run(&env), Code::LegacyOrigin);
        assert_eq!(env.meta.names(), before);
        if artifact != "authority" {
            assert_eq!(std::fs::read(path).unwrap(), b"preserve");
        }
    }
}

#[test]
fn b1_missing_approval_cannot_resume_approved_origin() {
    let env = Env::new();
    run(&env).unwrap();
    let before = env.meta.names();
    assert!(bootstrap::seed_publish(&env.input()).is_err());
    assert_eq!(before, env.meta.names());
    let other =
        AbsentSeedApproval::new("22222222222222222222222222222222".into(), "absent-v1").unwrap();
    assert_code(
        approved_publish(&env.input(), &other, TARGET),
        Code::LegacyOrigin,
    );
    let target = [TARGET, b" "].concat();
    assert_code(
        approved_publish(
            &env.input(),
            &AbsentSeedApproval::new(TENANT.into(), "absent-v1").unwrap(),
            &target,
        ),
        Code::Conflict,
    );
}

#[test]
fn b1_request_precedes_seed_and_intent_precedes_authority() {
    use cloud::fake::{Fault, Op};
    for leaf in ["approval-request.json", "seed-intent.json"] {
        let env = Env::new();
        env.meta.fault(Op::Get, leaf, Fault::Before, 2, 1);
        assert!(run(&env).is_err());
        assert!(matches!(
            env.input().authority.read(),
            Err(crate::server::authority::AuthorityError::Missing)
        ));
        assert!(!approved_local_receipt(&env).exists());
        if leaf == "approval-request.json" {
            assert!(
                !paths(env.dir.path(), env.input().seed_id)
                    .unwrap()
                    .0
                    .exists()
            );
        }
    }
    let env = Env::new();
    let dir = env.dir.path().to_path_buf();
    let seed_id = env.input().seed_id.to_owned();
    env.meta.hook(Op::Put, "approval-request.json", move || {
        assert!(!dir.join(format!("{seed_id}.vlite")).exists());
    });
    run(&env).unwrap();
}

#[test]
fn b1_unknown_without_readback_never_advances() {
    use cloud::fake::{Fault, Op};
    for leaf in LEAVES {
        let env = Env::new();
        env.meta.fault(Op::Put, leaf, Fault::Before, 0, 1);
        assert!(matches!(
            run(&env),
            Err(AuthorizationError::Pending(Pending::Readback))
        ));
        assert!(
            !env.meta
                .names()
                .iter()
                .any(|name| name.ends_with("no-readers-authorization.json"))
        );
        run(&env).unwrap();
        load(&env).unwrap();
    }
}

#[test]
fn b1_crash_matrix_preserves_artifacts_and_one_claim() {
    use cloud::fake::{Fault, Op};
    for leaf in LEAVES {
        for fault in [Fault::Before, Fault::After] {
            let env = Env::new();
            env.meta.fault(Op::Put, leaf, fault, 0, 1);
            let first = run(&env);
            if fault == Fault::Before {
                assert!(first.is_err());
            } else {
                first.unwrap();
            }
            let receipt = run(&env).unwrap();
            let authority = env.input().authority.read().unwrap();
            assert_eq!(authority.record.epoch, 1);
            assert_eq!(run(&env).unwrap(), receipt);
            assert_eq!(env.input().authority.read().unwrap(), authority);
        }
    }
    let env = Env::new();
    let request = names("seed/", TENANT)[0].clone();
    env.meta
        .fault(Op::Put, "seed-receipt.json", Fault::Before, 0, 1);
    assert!(run(&env).is_err());
    assert!(env.meta.raw(&request).is_some());
    std::fs::write(
        paths(&private_staging(&env), env.input().seed_id)
            .unwrap()
            .0,
        b"torn",
    )
    .unwrap();
    assert_code(run(&env), Code::ReceiptBinding);
    for skip in [0, 1] {
        let env = Env::new();
        env.meta
            .fault(Op::Put, "authority.json", Fault::Before, skip, 1);
        assert!(run(&env).is_err());
        run(&env).unwrap();
        assert_eq!(env.input().authority.read().unwrap().record.epoch, 1);
    }
    let env = Env::new();
    env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
    assert!(run(&env).is_err());
    let claimed = env.input().authority.read().unwrap();
    assert!(claimed.record.writer_id.is_some());
    assert!(claimed.record.head.is_none());
    assert!(run(&env).is_err());
    assert_eq!(env.input().authority.read().unwrap(), claimed);
    let env = Env::new();
    let receipt = run(&env).unwrap();
    let original = env.input().authority.read().unwrap();
    std::fs::remove_file(approved_local_receipt(&env)).unwrap();
    for index in [3, 4] {
        env.meta.remove(&names("seed/", TENANT)[index]);
    }
    assert_eq!(run(&env).unwrap(), receipt);
    assert_eq!(env.input().authority.read().unwrap(), original);
}

// Rebuild every reference after an edit, so binding tests cannot pass merely due to stale hashes.
fn rewrite(env: &Env, mut edit: impl FnMut(usize, &mut serde_json::Value)) {
    let paths = names("seed/", TENANT);
    let mut refs: Vec<ObjectRef> = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let mut value: serde_json::Value =
            serde_json::from_slice(&env.meta.raw(path).unwrap()).unwrap();
        edit(index, &mut value);
        match index {
            2 => {
                value["approval_request"] = serde_json::to_value(&refs[0]).unwrap();
                value["seed_receipt"] = serde_json::to_value(&refs[1]).unwrap();
            }
            3 => {
                value["seed_intent"] = serde_json::to_value(&refs[2]).unwrap();
                value["seed_receipt_digest"] = refs[1].sha256.clone().into();
            }
            4 => {
                for (field, source) in [
                    ("approval_request", 0),
                    ("seed_receipt", 1),
                    ("seed_intent", 2),
                    ("seed_publish_receipt", 3),
                ] {
                    value[field] = serde_json::to_value(&refs[source]).unwrap();
                }
            }
            _ => {}
        }
        let bytes = match index {
            0 => canonical(&serde_json::from_value::<Request>(value).unwrap()).unwrap(),
            1 => {
                let mut bytes =
                    serde_json::to_vec(&serde_json::from_value::<SeedReceipt>(value).unwrap())
                        .unwrap();
                bytes.push(b'\n');
                bytes
            }
            2 => canonical(&serde_json::from_value::<Intent>(value).unwrap()).unwrap(),
            3 => canonical(&serde_json::from_value::<ApprovedReceipt>(value).unwrap()).unwrap(),
            _ => canonical(&serde_json::from_value::<Authorization>(value).unwrap()).unwrap(),
        };
        env.meta.set_raw(path, &bytes);
        refs.push(read(env.meta.as_ref(), path).unwrap().unwrap().reference);
    }
}

#[test]
fn b1_foreign_tenant_lineage_identity_and_target_refuse() {
    for (field, foreign, code) in [
        (
            "tenant_id",
            "22222222222222222222222222222222",
            Code::Tenant,
        ),
        ("lineage", "fedcba9876543210", Code::Lineage),
        ("installation_id", "foreign", Code::Identity),
        ("scope_id", "foreign", Code::Identity),
        (
            "seed_id",
            "22222222222222222222222222222222",
            Code::Identity,
        ),
        (
            "archive_target_sha256",
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            Code::Target,
        ),
    ] {
        for index in [0, 2, 3, 4] {
            if field == "lineage" && index == 0 {
                continue;
            }
            let env = Env::new();
            run(&env).unwrap();
            rewrite(&env, |i, value| {
                if i == index {
                    value[field] = foreign.into();
                }
            });
            assert_code(load(&env), code);
        }
    }
    for field in [
        "account",
        "container",
        "coordination_container",
        "prefix",
        "endpoint",
    ] {
        let env = Env::new();
        run(&env).unwrap();
        rewrite(&env, |i, value| {
            if i != 1 {
                value["archive_target"][field] = "foreign".into();
            }
        });
        assert_code(load(&env), Code::Target);
    }
}

#[test]
fn b1_tampered_refs_and_foreign_paths_refuse() {
    for (index, field) in [
        (2, "approval_request"),
        (2, "seed_receipt"),
        (3, "seed_intent"),
        (4, "approval_request"),
        (4, "seed_intent"),
        (4, "seed_receipt"),
        (4, "seed_publish_receipt"),
    ] {
        for (part, replacement, code) in [
            ("name", "foreign/no-readers-authorization.json", Code::Path),
            (
                "sha256",
                "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
                Code::Digest,
            ),
            ("etag", "stale", Code::Etag),
        ] {
            let env = Env::new();
            run(&env).unwrap();
            let path = &names("seed/", TENANT)[index];
            let bytes = env.meta.raw(path).unwrap();
            let changed = match index {
                2 => {
                    let mut record: Intent = decode(&bytes).unwrap();
                    let reference = if field == "approval_request" {
                        &mut record.approval_request
                    } else {
                        &mut record.seed_receipt
                    };
                    alter_ref(reference, part, replacement);
                    canonical(&record).unwrap()
                }
                3 => {
                    let mut record: ApprovedReceipt = decode(&bytes).unwrap();
                    alter_ref(&mut record.seed_intent, part, replacement);
                    canonical(&record).unwrap()
                }
                _ => {
                    let mut record: Authorization = decode(&bytes).unwrap();
                    let reference = match field {
                        "approval_request" => &mut record.approval_request,
                        "seed_intent" => &mut record.seed_intent,
                        "seed_receipt" => &mut record.seed_receipt,
                        _ => &mut record.seed_publish_receipt,
                    };
                    alter_ref(reference, part, replacement);
                    canonical(&record).unwrap()
                }
            };
            env.meta.set_raw(path, &changed);
            // Earlier-edge validation precedes the now-stale later refs.
            assert_code(load(&env), code);
        }
    }
}

fn alter_ref(reference: &mut ObjectRef, part: &str, replacement: &str) {
    match part {
        "name" => reference.name = replacement.into(),
        "sha256" => reference.sha256 = replacement.into(),
        _ => reference.etag = replacement.into(),
    }
}

#[test]
fn b1_missing_intent_receipt_request_and_schema_refuse() {
    for (index, code) in [
        (0, Code::MissingRequest),
        (1, Code::MissingReceipt),
        (2, Code::MissingIntent),
        (3, Code::MissingReceipt),
        (4, Code::MissingAuthorization),
    ] {
        let env = Env::new();
        run(&env).unwrap();
        env.meta.remove(&names("seed/", TENANT)[index]);
        assert_code(load(&env), code);
    }
    for index in [0, 2, 3, 4] {
        let env = Env::new();
        run(&env).unwrap();
        rewrite(&env, |i, value| {
            if i == index {
                value["schema"] = "foreign/1".into();
            }
        });
        assert_code(load(&env), Code::Schema);
        let env = Env::new();
        run(&env).unwrap();
        rewrite(&env, |i, value| {
            if i == index {
                value["no_readers_approval"]["mode"] = "readers".into();
            }
        });
        assert_code(load(&env), Code::Approval);
    }
}

#[test]
fn b1_historical_publication_is_authenticated_not_just_json() {
    for field in ["database", "writer", "epoch", "head"] {
        let env = Env::new();
        run(&env).unwrap();
        rewrite(&env, |index, value| match (field, index) {
            ("database", 1) => value["database_digest"] = "f".repeat(64).into(),
            ("database", 2) => value["database_digest"] = "f".repeat(64).into(),
            ("writer", 3) => value["writer_id"] = "f".repeat(32).into(),
            ("epoch", 3) => value["epoch"] = 2.into(),
            ("head", 3) => {
                value["head"]["set_id"] = "19700101T000000Z-0123456789abcdef".into();
            }
            _ => {}
        });
        assert_code(
            load(&env),
            if field == "head" {
                Code::Store
            } else {
                Code::Publication
            },
        );
    }
    let env = Env::new();
    run(&env).unwrap();
    let lineage = env.input().authority.read().unwrap().record.lineage;
    // Historical proof does not depend on today's authority or its writer/epoch.
    env.meta.remove("seed/authority.json");
    load_with(&env, TENANT, "installation", "scope", &lineage, TARGET).unwrap();
    let manifest = env
        .data
        .names()
        .into_iter()
        .find(|name| name.ends_with("manifest.json"))
        .unwrap();
    env.data.set_raw(&manifest, b"forged");
    assert_code(
        load_with(&env, TENANT, "installation", "scope", &lineage, TARGET),
        Code::Store,
    );
}

#[test]
fn fix_r2_unknown_pristine_sources_are_pending_before_any_write() {
    use cloud::fake::{Fault, Op};
    for (op, root) in [
        (Op::Get, "owner.json"),
        (Op::List, "sets/"),
        (Op::List, "reader-pins/"),
        (Op::List, "writer-attempts/"),
        (Op::List, "seed-origins/v1/"),
    ] {
        let env = Env::new();
        env.meta.fault(op, root, Fault::Before, 0, 1);
        assert_eq!(
            run(&env),
            Err(AuthorizationError::Pending(Pending::Unreadable)),
            "{root}"
        );
        assert!(env.meta.names().is_empty());
        assert!(!private_staging(&env).exists());
    }
    let env = Env::new();
    env.data.fault(Op::List, "sets/", Fault::Before, 0, 1);
    assert_eq!(
        run(&env),
        Err(AuthorizationError::Pending(Pending::Unreadable))
    );
    assert!(env.meta.names().is_empty());
}

#[test]
fn fix_r6_oversize_local_engine_receipt_reports_capacity() {
    use cloud::fake::{Fault, Op};
    let env = Env::new();
    env.meta
        .fault(Op::Put, "seed-receipt.json", Fault::Before, 0, 1);
    assert!(run(&env).is_err());
    let receipt = paths(&private_staging(&env), env.input().seed_id)
        .unwrap()
        .1;
    let bytes = vec![b' '; MAX_BYTES as usize + 1];
    std::fs::write(&receipt, &bytes).unwrap();
    assert_code(run(&env), Code::Capacity);
    assert_eq!(std::fs::read(receipt).unwrap(), bytes);
    assert!(env.meta.raw(&names("seed/", TENANT)[2]).is_none());
}

#[test]
fn b1_reader_policy_digest_is_not_database_or_inventory_digest() {
    let env = Env::new();
    run(&env).unwrap();
    let proof = load(&env).unwrap();
    let expected = br#"{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}"#;
    assert_eq!(proof.configuration_sha256(), sha256_hex(expected));
    assert_ne!(proof.configuration_sha256(), env.input().config.digest());
}

fn successor(env: &Env) -> VerifiedEnrollment {
    use crate::server::{
        reader_apply::enrollment, writer_authority::image, writer_fence::first_head,
    };
    let input = env.input();
    let observed = input.authority.read().unwrap();
    let archive = input
        .sets
        .open_archive_ha_at(observed.record.head.as_ref().unwrap())
        .unwrap();
    let prepared = input
        .authority
        .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
        .unwrap();
    let (claim, _) = input.authority.claim(&prepared, 2_000).unwrap();
    let mut ha = archive.manifest;
    let uploads: Vec<_> = ha
        .manifest
        .objects
        .iter()
        .map(|entry| {
            cloud::Upload::bytes(
                if entry.role == cloud::ROLE_DATABASE {
                    cloud::ROLE_DATABASE
                } else {
                    cloud::ROLE_BUNDLE
                },
                env.data
                    .raw(&format!(
                        "seed/sets/{}/objects/{}",
                        ha.manifest.set_id, entry.sha256
                    ))
                    .unwrap(),
            )
        })
        .collect();
    ha.manifest.set_id = cloud::new_set_id(2_000).unwrap();
    ha.authority.epoch = claim.epoch;
    ha.authority.writer_id = claim.writer_id.clone();
    input
        .sets
        .publish_ha(
            input.authority,
            &claim,
            &ha,
            &uploads,
            2_000,
            &cloud::fake::open,
        )
        .unwrap();
    let observed = input.authority.read().unwrap();
    let record = &observed.record;
    let base = record.base.as_ref().unwrap();
    let bytes = serde_json::to_vec(&image::Receipt {
        schema: "vlite.writer-image-receipt/1".into(),
        attempt: image::AttemptRecord {
            installation_id: record.installation_id.clone(),
            scope_id: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            target: serde_json::from_slice(TARGET).unwrap(),
            epoch: record.epoch,
            nonce: "b".repeat(32),
            revision: "a".repeat(32),
            etag: "\"source\"".into(),
            base: image::BaseRef {
                set_id: base.set_id.clone(),
                epoch: base.epoch,
                sequence: base.sequence,
                manifest_sha256: base.manifest_sha256.clone(),
            },
        },
        writer_id: record.writer_id.clone().unwrap(),
        claim_epoch: record.epoch,
        claim_revision: "c".repeat(32),
        claimed_unix_ms: 2_000,
    })
    .unwrap();
    image::decode_claim_receipt(&bytes).unwrap();
    env.meta
        .put(
            &image::coordination_name("seed/", record.epoch, "claim.json"),
            &bytes,
            Cond::Create,
        )
        .unwrap();
    let first = first_head::FirstHead {
        schema: "vlite.writer-first-head/1".into(),
        epoch: record.epoch,
        writer_id: record.writer_id.clone().unwrap(),
        attempt_nonce: "b".repeat(32),
        claim_receipt_sha256: sha256_hex(&bytes),
        head: record.head.clone().unwrap(),
        head_revision: record.revision.clone(),
        head_etag: observed.etag,
        memory_binding_generation: 0,
    }
    .encode()
    .unwrap();
    env.meta
        .put(
            &first_head::first_head_name("seed/", record.epoch),
            &first,
            Cond::Create,
        )
        .unwrap();
    enrollment::verify(input.sets, "seed/", TARGET, enrollment::Expect::default()).unwrap()
}

fn absent_plan(verified: &VerifiedEnrollment, proof: &VerifiedSeedAbsent) -> closure::Plan {
    let target = verified.target();
    closure::Plan {
        binding: closure::Binding {
            operation: "operation".into(),
            lifecycle_generation: 1,
            epoch: target.epoch,
            writer: target.writer_id.clone(),
            nonce: target.startup_attempt_nonce.clone(),
            binding_generation: target.memory_binding_generation,
            authority: closure::Authority::NoReadersAuthorization(proof.reference().clone()),
        },
        inventory: closure::Inventory {
            revision: "d".repeat(64),
            configuration_sha256: proof.configuration_sha256().into(),
            desired: 0,
            old: vec![],
            successors: vec![],
            current: vec![],
            replacement: vec![],
            inflight: vec![],
            restores: vec![],
            writer_roots: vec![],
        },
        route: closure::Route {
            generation: 1,
            sha256: "e".repeat(64),
            readers: vec![],
            binding_generation: 0,
        },
    }
}

#[test]
fn b1_live_k1_target_hash_is_not_seed_archive_hash() {
    let env = Env::new();
    run(&env).unwrap();
    let verified = successor(&env);
    let proof = load(&env).unwrap();
    assert_eq!(verified.target().archive_target_sha256, sha256_hex(TARGET));
    assert_ne!(verified.binding().target_sha256, sha256_hex(TARGET));
    let plan = absent_plan(&verified, &proof);
    let origin = ResolvedSeedOrigin::for_test(Origin {
        sets: env.input().sets,
        tenant: TENANT,
        installation: "installation",
        scope: "scope",
        lineage: verified.target().lineage.as_str(),
        target_bytes: TARGET,
    });
    let retained = read(env.meta.as_ref(), &proof.reference().name)
        .unwrap()
        .unwrap();
    let verify = |plan: &closure::Plan| {
        verify_no_readers_authorization(
            &origin,
            RetainedAuthorization {
                name: &retained.reference.name,
                bytes: &retained.bytes,
                etag: &retained.reference.etag,
                expected: proof.reference(),
            },
            &verified,
            plan,
        )
    };
    assert_eq!(verify(&plan).unwrap().reference(), proof.reference());
    for wrong in [env.input().config.digest(), "f".repeat(64)] {
        let mut plan = plan.clone();
        plan.inventory.configuration_sha256 = wrong;
        assert_code(verify(&plan), Code::Configuration);
    }
    let mut foreign = plan.clone();
    foreign.binding.epoch += 1;
    assert_code(verify(&foreign), Code::LiveBinding);
    let mut readers = plan.clone();
    readers.route.readers.push("reader".into());
    assert_code(verify(&readers), Code::Configuration);
    let record = env.input().authority.read().unwrap();
    env.input()
        .authority
        .prepare_transfer(&record, record.record.epoch, &record.record.revision)
        .unwrap();
    assert_code(verify(&plan), Code::LiveBinding);
}

#[test]
fn fix_r4_each_per_call_comparison_has_its_exact_refusal() {
    let env = Env::new();
    run(&env).unwrap();
    let verified = successor(&env);
    let proof = load(&env).unwrap();
    let retained = read(env.meta.as_ref(), &proof.reference().name)
        .unwrap()
        .unwrap();
    let initial = absent_plan(&verified, &proof);
    let head = env.input().authority.read().unwrap().record.head.unwrap();
    for field in [
        "epoch",
        "writer",
        "nonce",
        "binding_generation",
        "route_generation",
        "installation",
        "scope",
        "lineage",
        "archive_digest",
        "desired",
        "old",
        "successors",
        "current",
        "replacement",
        "inflight",
        "restores",
        "configuration",
        "route_readers",
    ] {
        let mut plan = initial.clone();
        let mut origin = Origin {
            sets: env.input().sets,
            tenant: TENANT,
            installation: "installation",
            scope: "scope",
            lineage: &verified.target().lineage,
            target_bytes: TARGET,
        };
        let reader = closure::Reader {
            id: "reader".into(),
            slot: closure::Root {
                volume: "volume".into(),
                ancestors: vec!["root".into()],
            },
            head: head.clone(),
        };
        let reference = closure::ReferenceClosure {
            head: head.clone(),
            manifest: proof.reference().clone(),
            segments: vec![],
            index: None,
        };
        let other_target = [TARGET, b" "].concat();
        let code = match field {
            "epoch" => {
                plan.binding.epoch += 1;
                Code::LiveBinding
            }
            "writer" => {
                plan.binding.writer = "f".repeat(32);
                Code::LiveBinding
            }
            "nonce" => {
                plan.binding.nonce = "f".repeat(32);
                Code::LiveBinding
            }
            "binding_generation" => {
                plan.binding.binding_generation += 1;
                Code::LiveBinding
            }
            "route_generation" => {
                plan.route.binding_generation += 1;
                Code::LiveBinding
            }
            "installation" => {
                origin.installation = "foreign";
                Code::LiveBinding
            }
            "scope" => {
                origin.scope = "foreign";
                Code::LiveBinding
            }
            "lineage" => {
                origin.lineage = "fedcba9876543210";
                Code::LiveBinding
            }
            "archive_digest" => {
                origin.target_bytes = &other_target;
                Code::LiveBinding
            }
            "desired" => {
                plan.inventory.desired = 1;
                Code::Configuration
            }
            "old" => {
                plan.inventory.old.push(reader);
                Code::Configuration
            }
            "successors" => {
                plan.inventory.successors.push(reader);
                Code::Configuration
            }
            "current" => {
                plan.inventory.current.push(reference);
                Code::Configuration
            }
            "replacement" => {
                plan.inventory.replacement.push(reference);
                Code::Configuration
            }
            "inflight" => {
                plan.inventory.inflight.push(closure::Work {
                    id: "work".into(),
                    reader: "reader".into(),
                    head: head.clone(),
                });
                Code::Configuration
            }
            "restores" => {
                plan.inventory.restores.push("restore".into());
                Code::Configuration
            }
            "configuration" => {
                plan.inventory.configuration_sha256 = "f".repeat(64);
                Code::Configuration
            }
            _ => {
                plan.route.readers.push("reader".into());
                Code::Configuration
            }
        };
        let result = verify_no_readers_authorization(
            &ResolvedSeedOrigin::for_test(origin),
            RetainedAuthorization {
                name: &retained.reference.name,
                bytes: &retained.bytes,
                etag: &retained.reference.etag,
                expected: proof.reference(),
            },
            &verified,
            &plan,
        );
        assert!(
            matches!(result, Err(AuthorizationError::Refused(found)) if found == code),
            "{field}: expected {code:?}"
        );
    }
}

#[test]
fn b1_source_change_on_reentry_is_not_cached_success() {
    for index in 0..5 {
        for change_kind in ["remove", "etag", "bytes"] {
            let env = Env::new();
            run(&env).unwrap();
            let previous = load(&env).unwrap().reference().clone();
            let path = names("seed/", TENANT)[index].clone();
            let memory = env.meta.clone();
            let change = path.clone();
            let mut bytes = env.meta.raw(&path).unwrap();
            if change_kind == "bytes" {
                bytes.push(b' ');
            }
            // Authorization is read once as a presence check and again in the chain.
            // Authority + presence + five records + historical Published record precede closing reads.
            env.meta.hook_nth(8 + index, move || {
                if change_kind == "remove" {
                    memory.remove(&change);
                } else {
                    memory.set_raw(&change, &bytes);
                }
            });
            let result = load(&env);
            assert!(matches!(
                result,
                Err(AuthorizationError::Pending(Pending::Changed))
            ));
            env.meta.disarm_nth();
            if change_kind == "remove" {
                assert!(env.meta.raw(&path).is_none());
            }
            // A later call also refuses, rather than reusing the earlier proof.
            if index == 4 && change_kind == "etag" {
                let next = load(&env).unwrap();
                assert_code(check_ref(&previous, next.reference()), Code::Etag);
            } else {
                assert!(load(&env).is_err());
            }
        }
    }
}

struct Scripted {
    reads: std::sync::atomic::AtomicUsize,
    result: u8,
    body: Option<Vec<u8>>,
    etag: String,
}

impl ObjectStore for Scripted {
    fn get(&self, _: &str, _: u64) -> std::result::Result<cloud::Blob, StoreError> {
        if self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            return Err(StoreError::NotFound);
        }
        self.body
            .as_ref()
            .map(|bytes| cloud::Blob {
                bytes: bytes.clone(),
                etag: self.etag.clone(),
            })
            .ok_or(StoreError::NotFound)
    }
    fn put(&self, _: &str, _: &[u8], cond: Cond<'_>) -> std::result::Result<String, StoreError> {
        assert!(matches!(cond, Cond::Create));
        match self.result {
            0 => Ok("ack-etag-not-readback-etag".into()),
            1 => Err(StoreError::Conflict),
            2 => Err(StoreError::Unknown("must-not-leak-secret".into())),
            3 => Err(StoreError::TooLarge),
            _ => Err(StoreError::Failed("must-not-leak-secret".into())),
        }
    }
    fn download(
        &self,
        _: &str,
        _: &mut dyn std::io::Write,
        _: u64,
    ) -> std::result::Result<u64, StoreError> {
        panic!("no download")
    }
    fn put_file(&self, _: &str, _: &Path, _: Cond<'_>) -> std::result::Result<String, StoreError> {
        panic!("no put_file")
    }
    fn delete(&self, _: &str) -> std::result::Result<(), StoreError> {
        panic!("no delete")
    }
    fn list(&self, _: &str) -> std::result::Result<Vec<String>, StoreError> {
        panic!("no list")
    }
}

fn scripted(result: u8, body: Option<Vec<u8>>, etag: &str) -> Scripted {
    Scripted {
        reads: std::sync::atomic::AtomicUsize::new(0),
        result,
        body,
        etag: etag.into(),
    }
}

#[test]
fn b1_create_only_adopts_only_exact_readback() {
    for leaf in LEAVES {
        for result in 0..3 {
            let store = scripted(result, Some(b"exact".to_vec()), "\"actual!etag\"");
            let reference = retain(&store, leaf, b"exact").unwrap();
            assert_eq!(reference.etag, "\"actual!etag\"");
            assert_eq!(reference.sha256, sha256_hex(b"exact"));
            for bytes in [b"unequal".to_vec(), b"exact\n".to_vec()] {
                let store = scripted(result, Some(bytes), "readback");
                assert_code(
                    retain(&store, leaf, b"exact"),
                    if result == 0 {
                        Code::ReadbackMismatch
                    } else {
                        Code::Conflict
                    },
                );
            }
            let store = scripted(result, None, "readback");
            assert!(matches!(
                retain(&store, leaf, b"exact"),
                Err(AuthorizationError::Pending(Pending::Readback))
            ));
        }
    }
}

#[test]
fn b1_limits_nonregular_files_and_store_failures_refuse() {
    for (error, code, status) in [
        (
            AuthorizationError::Pending(Pending::Readback),
            "cloud_store_unavailable",
            StatusCode::SERVICE_UNAVAILABLE,
        ),
        (
            refused(Code::Store),
            "cloud_store_failed",
            StatusCode::BAD_GATEWAY,
        ),
        (
            unavailable_origin(),
            "seed_configuration_unsupported",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let error = api(error);
        assert_eq!(error.code, code);
        assert_eq!(error.status, status);
    }
    assert!(bounded(&vec![0; MAX_BYTES as usize]).is_ok());
    assert_code(bounded(&vec![0; MAX_BYTES as usize + 1]), Code::Capacity);
    for (store, code) in [
        (
            scripted(0, Some(vec![0; MAX_BYTES as usize + 1]), "tag"),
            Code::Capacity,
        ),
        (scripted(0, Some(b"exact".to_vec()), ""), Code::Etag),
        (scripted(3, None, "tag"), Code::Capacity),
        (scripted(4, None, "tag"), Code::Store),
    ] {
        let error = retain(&store, "name", b"exact").unwrap_err();
        assert_eq!(error, refused(code));
        assert!(!format!("{error:?}").contains("must-not-leak-secret"));
    }
    for kind in ["directory", "torn", "oversize"] {
        let env = Env::new();
        run(&env).unwrap();
        let path = approved_local_receipt(&env);
        std::fs::remove_file(&path).unwrap();
        match kind {
            "directory" => std::fs::create_dir(&path).unwrap(),
            "torn" => std::fs::write(&path, b"{").unwrap(),
            _ => std::fs::write(&path, vec![b'x'; MAX_BYTES as usize + 1]).unwrap(),
        }
        assert!(run(&env).is_err());
        assert!(path.exists());
    }
}

#[cfg(unix)]
#[test]
fn b1_local_symlink_receipt_is_preserved_and_refused() {
    let env = Env::new();
    run(&env).unwrap();
    let path = approved_local_receipt(&env);
    let target = env.dir.path().join("original");
    std::fs::rename(&path, &target).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(run(&env).is_err());
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn b1_new_records_have_independent_canonical_goldens() {
    const APPROVAL: &[u8] = br#"{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}"#;
    assert_eq!(canonical(&approval()).unwrap(), APPROVAL);
    // Wire-only short identities isolate field order from the separately tested binding grammar.
    const REQUEST: &[u8] = br#"{"schema":"vlite.seed-absent-request/1","tenant_id":"t","installation_id":"i","scope_id":"s","seed_id":"d","seed_configuration_digest":"c","archive_target":{"account":"a","container":"b","coordination_container":"c","prefix":"p/","endpoint":null},"archive_target_sha256":"h","no_readers_approval":{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}}"#;
    const INTENT: &[u8] = br#"{"schema":"vlite.seed-absent-intent/1","tenant_id":"t","installation_id":"i","scope_id":"s","seed_id":"d","lineage":"l","archive_target":{"account":"a","container":"b","coordination_container":"c","prefix":"p/","endpoint":null},"archive_target_sha256":"h","seed_configuration_digest":"c","database_digest":"b","no_readers_approval":{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"},"approval_request":{"name":"r","sha256":"h","etag":"\"e\""},"seed_receipt":{"name":"s","sha256":"h","etag":"\"e\""}}"#;
    const RECEIPT: &[u8] = br#"{"schema":"vlite.tenant-seed-publish-receipt/2","seed_receipt_digest":"h","writer_id":"w","epoch":1,"head":{"epoch":1,"set_id":"s","manifest_sha256":"m","index_sha256":null,"sequence":0,"chain_sha256":"c"},"tenant_id":"t","installation_id":"i","scope_id":"s","seed_id":"d","lineage":"l","archive_target":{"account":"a","container":"b","coordination_container":"c","prefix":"p/","endpoint":null},"archive_target_sha256":"h","no_readers_approval":{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"},"seed_intent":{"name":"i","sha256":"h","etag":"\"e\""}}"#;
    const AUTHORIZATION: &[u8] = br#"{"schema":"vlite.seed-no-readers-authorization/1","tenant_id":"t","installation_id":"i","scope_id":"s","seed_id":"d","lineage":"l","archive_target":{"account":"a","container":"b","coordination_container":"c","prefix":"p/","endpoint":null},"archive_target_sha256":"h","seed_configuration_digest":"c","no_readers_approval":{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"},"approval_request":{"name":"r","sha256":"h","etag":"\"e\""},"seed_intent":{"name":"i","sha256":"h","etag":"\"e\""},"seed_receipt":{"name":"s","sha256":"h","etag":"\"e\""},"seed_publish_receipt":{"name":"p","sha256":"h","etag":"\"e\""}}"#;
    assert_eq!(
        canonical(&decode::<Request>(REQUEST).unwrap()).unwrap(),
        REQUEST
    );
    assert_eq!(
        canonical(&decode::<Intent>(INTENT).unwrap()).unwrap(),
        INTENT
    );
    assert_eq!(
        canonical(&decode::<ApprovedReceipt>(RECEIPT).unwrap()).unwrap(),
        RECEIPT
    );
    assert_eq!(
        canonical(&decode::<Authorization>(AUTHORIZATION).unwrap()).unwrap(),
        AUTHORIZATION
    );
    for (bytes, hash) in [
        (
            APPROVAL,
            "f3116fb53c2c660de2027fc19a08cde9368f3962abdcc7afb4b566eadd38d87f",
        ),
        (
            REQUEST,
            "9effd685bfe46157f91b8ce2c1bec715b13b304f2452d398339da7b378876c51",
        ),
        (
            INTENT,
            "8f149e222c716694c6c626586023c151a2442b993127310440015601a6b658b8",
        ),
        (
            RECEIPT,
            "c5b83e1a45920398f5f68ad359b87a822570ef5fa100d649367dea0e9d143618",
        ),
        (
            AUTHORIZATION,
            "e899539caa07ff330b6bb8bfef977f73e2335087eff731ab21ac13804f754e2b",
        ),
    ] {
        assert_eq!(sha256_hex(bytes), hash);
    }
    let env = Env::new();
    run(&env).unwrap();
    for index in [0, 2, 3, 4] {
        let original = env.meta.raw(&names("seed/", TENANT)[index]).unwrap();
        fn valid(index: usize, bytes: &[u8]) -> bool {
            match index {
                0 => decode::<Request>(bytes).is_ok(),
                2 => decode::<Intent>(bytes).is_ok(),
                3 => decode::<ApprovedReceipt>(bytes).is_ok(),
                _ => decode::<Authorization>(bytes).is_ok(),
            }
        }
        assert!(valid(index, &original));
        for suffix in [b"\n".as_slice(), b" ".as_slice()] {
            assert!(!valid(index, &[original.as_slice(), suffix].concat()));
        }
        let text = std::str::from_utf8(&original).unwrap();
        for replacement in [
            text.replacen('{', "{\"extra\":1,", 1),
            text.replacen('{', "{\"schema\":\"duplicate\",", 1),
            text.replacen(
                "\"no_readers_approval\":{",
                "\"no_readers_approval\":null,\"unused\":{",
                1,
            ),
            text.replace(",\"endpoint\":null", ""),
        ] {
            assert!(!valid(index, replacement.as_bytes()));
        }
    }
}
#[path = "no_readers_authorization_k4_tests.rs"]
mod k4_composition;
