//! DD-009 S3 runtime tests for the opt-in disposable writer: the archive
//! policy budget, the first baseline, cut receipts and quarantine-only
//! collection. Legacy behaviour is covered by the existing tests in
//! `backup_policy.rs`, which this file does not change.
use super::tests::{BASE, Env, archiving, code, setup};
use super::*;
use crate::CommitRefusal;
use crate::server::authority::{AuthorityStore, HeadRef, WriterProfile};
use crate::server::cloud_backup::fake::{Fault, Op};
use crate::server::cloud_backup::work::AttemptWork;
use crate::server::cloud_backup::work::fake::{Events, Fake};
use crate::server::writer_authority::barrier::{self, Barrier, Site};
use crate::server::writer_fence::admission::{
    Budget,
    tests::{budget, claim_linkage, target},
};
use crate::server::writer_fence::attempt::{AttemptIdentity, AttemptNonce};
use crate::server::writer_fence::first_head::{decode_first_head, first_head_name};
use crate::server::writer_fence::{State as FenceState, WriterFence};

fn writer_policy(dir: &FilePath, budget: Option<Value>, extra: Value) -> Result<Policy, String> {
    let mut value = json!({"target": target(), "enabled": true, "drill_every": 0,
        "archive": {"enabled": true, "interval_secs": 60}});
    if let Some(budget) = budget {
        value["disposable_writer"] = budget;
    }
    for (key, item) in extra.as_object().unwrap() {
        value[key] = item.clone();
    }
    let file = dir.join("policy.json");
    std::fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    read_writer_policy(&file).map_err(|error| error.to_string())
}

/// DD-009 S3 (a): both caps are required JSON integers with no default; an
/// explicit zero is a valid budget; anything else refuses at startup.
#[test]
fn disposable_budget_requires_explicit_complete_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    for (commits, bytes) in [(0, 0), (1, 1), (5, 4096), (u64::MAX, u64::MAX)] {
        let policy = writer_policy(dir, Some(budget(commits, bytes)), json!({})).unwrap();
        assert_eq!(
            serde_json::to_value(&policy).unwrap()["disposable_writer"],
            budget(commits, bytes)
        );
    }
    let refused = |result: Result<Policy, String>, why: &str| {
        let error = result.err().unwrap_or_else(|| panic!("{why}: accepted"));
        assert!(
            error.starts_with("invalid_arguments: archive_policy_invalid: "),
            "{why}: {error}"
        );
    };
    for bad in [
        json!({}),
        json!({"max_unarchived_commits": 5}),
        json!({"max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": "5", "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": 5, "max_unarchived_bytes": 1.5}),
        json!({"max_unarchived_commits": -1, "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": null, "max_unarchived_bytes": 4096}),
        json!({"max_unarchived_commits": 5, "max_unarchived_bytes": 4096, "default": 1}),
        json!(5),
    ] {
        refused(
            writer_policy(dir, Some(bad.clone()), json!({})),
            &bad.to_string(),
        );
    }
    // Beyond u64 range, written as raw JSON text.
    let file = dir.join("policy.json");
    let mut text = serde_json::to_string(&json!({"target": target(), "enabled": true,
        "drill_every": 0, "archive": {"enabled": true}, "disposable_writer": budget(5, 4096)}))
    .unwrap();
    text = text.replace("4096", "18446744073709551616");
    std::fs::write(&file, text).unwrap();
    refused(
        read_writer_policy(&file).map_err(|error| error.to_string()),
        "u64 overflow",
    );
    // A disposable budget needs archiving, and collection is quarantine
    // only (DD-009 decision 2f): retention never deletes its sets.
    for extra in [
        json!({"enabled": false}),
        json!({"archive": {"enabled": false}}),
        json!({"retention_enabled": true}),
    ] {
        refused(
            writer_policy(dir, Some(budget(5, 4096)), extra.clone()),
            &extra.to_string(),
        );
    }
    // Retention stays available to every other writer policy.
    writer_policy(dir, None, json!({"retention_enabled": true})).unwrap();
}

/// DD-009 S3 (b2), coordinator decision 12b: a disposable writer never
/// drills. A drill downloads a whole set into scratch on the image volume,
/// outside S2's free-space check and S6's reservation, so its policy needs
/// an explicit `drill_every` 0 (the default is 24), refused with exactly
/// the text the S7 template renders. Every other policy keeps drilling.
#[test]
fn disposable_policy_needs_drill_every_zero() {
    const REFUSAL: &str = "disposable_writer needs drill_every 0";
    let disposable = |extra: Value| -> Policy {
        let mut value = json!({"target": target(), "enabled": true,
            "archive": {"enabled": true, "interval_secs": 60},
            "disposable_writer": budget(5, 4096)});
        for (key, item) in extra.as_object().unwrap() {
            value[key] = item.clone();
        }
        serde_json::from_value(value).unwrap()
    };
    for (extra, why) in [
        (json!({}), "the default"),
        (json!({"drill_every": 1}), "1"),
        (json!({"drill_every": 100}), "100"),
    ] {
        let policy = disposable(extra);
        assert!(policy.drill_every > 0, "{why}");
        assert_eq!(policy.validate(), Err(REFUSAL.to_owned()), "{why}");
    }
    disposable(json!({"drill_every": 0})).validate().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let error = writer_policy(
        dir.path(),
        Some(budget(5, 4096)),
        json!({"drill_every": 24}),
    )
    .unwrap_err();
    assert!(
        error.starts_with("invalid_arguments: archive_policy_invalid: "),
        "{error}"
    );
    let (env, _) = setup_disposable(Budget {
        commits: 5,
        bytes: 4096,
    });
    let h = Handle::new(&env.service);
    let mut drilling = disposable_policy(5, 4096);
    drilling.drill_every = 24;
    let refused = env.runtime.configure(drilling, &h, BASE).unwrap_err();
    assert_eq!(
        (refused.status, refused.code, refused.message.as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, "invalid_input", REFUSAL)
    );
    assert!(env.runtime.view().unwrap()["policy"].is_null());
    let mut legacy = disposable(json!({"drill_every": 24}));
    legacy.disposable_writer = None;
    legacy.validate().unwrap();
    writer_policy(dir.path(), None, json!({"drill_every": 24})).unwrap();
}

pub(super) const INSTALLATION_ID: &str = "0123456789abcdef";

/// A file-backed runtime whose service is a serving DD-009 disposable
/// writer with `budget`, claimed on the runtime's target and started as S2
/// starts one: serve mode writer, and the commit meter installed on the
/// database before it serves (CR-S3-1 step 3). The runtime has the
/// attempt's work port (the test fake; port-mandatory since CR-S3-7). The
/// archive policy is not configured yet, and the data latch is closed.
pub(super) fn setup_disposable(budget: Budget) -> (Env, AuthorityStore) {
    setup_disposable_as(budget, 5)
}

/// The test fake's work port for `identity`, as slice C installs its own.
pub(super) fn fake_port(identity: &AttemptIdentity) -> Arc<dyn AttemptWork> {
    Arc::new(Fake::new(identity.clone(), Events::default()))
}

/// `setup_disposable` for the startup attempt `[nonce; 16]`: tests that arm
/// a barrier or read the process-wide log use their own attempt. The target's
/// authority record is created `disposable-v1`, as for every managed target.
pub(super) fn setup_disposable_as(budget: Budget, nonce: u8) -> (Env, AuthorityStore) {
    let mut env = setup();
    env.runtime.seed_installation(INSTALLATION_ID).unwrap();
    let store = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
    let lineage = lineage_hex(env.service.lineage).unwrap();
    let prepared = store
        .create_profiled(
            INSTALLATION_ID,
            "runtime",
            &lineage,
            Some(WriterProfile::DisposableV1),
        )
        .unwrap();
    let (claim, _) = store.claim(&prepared, BASE).unwrap();
    let identity = AttemptIdentity {
        installation_id: INSTALLATION_ID.into(),
        scope_id: "runtime".into(),
        lineage,
        target: serde_json::from_value(target()).unwrap(),
        epoch: claim.epoch,
        writer_id: claim.writer_id.clone(),
        attempt: AttemptNonce::new([nonce; 16]),
    };
    Arc::get_mut(&mut env.runtime)
        .expect("the fixture's runtime is not shared yet")
        .work = Some(fake_port(&identity));
    let fence = WriterFence::disposable(
        AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
        claim,
        identity,
        claim_linkage(),
        budget,
    )
    .unwrap();
    fence.transition(FenceState::Recovering).unwrap();
    fence.transition(FenceState::Serving).unwrap();
    Arc::get_mut(&mut env.service.serve).unwrap().mode = crate::server::ServeMode::Writer;
    fence
        .install_meter(env.service.database.write().unwrap().as_mut().unwrap())
        .unwrap();
    env.service.writer_fence = fence;
    (env, store)
}

pub(super) fn disposable_policy(commits: u64, bytes: u64) -> Policy {
    let mut policy = archiving();
    policy.disposable_writer = Some(DisposableWriterPolicy {
        max_unarchived_commits: commits,
        max_unarchived_bytes: bytes,
    });
    policy
}

/// DD-009 S3 (b): a runtime policy can neither give a budget to a writer S2
/// did not enroll nor change or remove a disposable writer's budget, which
/// is fixed for the startup attempt.
#[test]
fn runtime_policy_budget_matches_the_writer_profile() {
    let env = setup();
    let h = Handle::new(&env.service);
    assert_eq!(
        code(env.runtime.configure(disposable_policy(5, 4096), &h, BASE)),
        "archive_policy_invalid"
    );
    assert!(env.runtime.view().unwrap()["policy"].is_null());
    env.runtime.configure(archiving(), &h, BASE).unwrap();
    assert_eq!(
        code(env.runtime.configure(disposable_policy(5, 4096), &h, BASE)),
        "archive_policy_invalid"
    );
    assert_eq!(env.runtime.view().unwrap()["policy"], json!(archiving()));

    let (env, _) = setup_disposable(Budget {
        commits: 5,
        bytes: 4096,
    });
    let h = Handle::new(&env.service);
    for (policy, why) in [
        (archiving(), "no budget"),
        (disposable_policy(6, 4096), "other commits"),
        (disposable_policy(5, 4097), "other bytes"),
    ] {
        assert_eq!(
            code(env.runtime.configure(policy, &h, BASE)),
            "archive_policy_invalid",
            "{why}"
        );
    }
    assert!(env.runtime.view().unwrap()["policy"].is_null());
    env.runtime
        .configure(disposable_policy(5, 4096), &h, BASE)
        .unwrap();
    assert_eq!(
        env.runtime.view().unwrap()["policy"]["disposable_writer"],
        budget(5, 4096)
    );
}

/// DD-009 S3 (c), coordinator decision 12b: a disposable writer never
/// drills or restores. Either would download a whole set into scratch on
/// the image volume, outside S2's free-space check and S6's reservation, so
/// both are refused first (no connection, pin, scratch or admin directory),
/// at the runtime and at the route, where the admin directory check would
/// otherwise answer first. A plain writer on the same runtime goes on to
/// look the set up, as before.
#[tokio::test]
async fn disposable_writer_never_drills_or_restores() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    const SET: &str = "20250101T000000Z-0123456789abcdef";
    const DRILL: &str = "cloud_backup_drill_disabled";
    const RESTORE: &str = "cloud_backup_restore_disabled";
    let (env, _) = setup_disposable(Budget {
        commits: 5,
        bytes: 4096,
    });
    let admin = tempfile::tempdir().unwrap();
    let h = Handle::new(&env.service);
    env.runtime
        .configure(disposable_policy(5, 4096), &h, BASE)
        .unwrap();
    let refused = |result: Result<Value, ApiError>, expected: &str| {
        let error = result.unwrap_err();
        assert_eq!((error.status, error.code), (StatusCode::CONFLICT, expected));
    };
    refused(env.runtime.drill(&h, SET), DRILL);
    refused(env.runtime.restore(&h, SET, admin.path()), RESTORE);
    assert!(std::fs::read_dir(admin.path()).unwrap().next().is_none());

    let mut service = env.service.clone();
    let state = admin::AdminState::default();
    let _ = state.cloud.set(env.runtime.clone());
    service.admin = Arc::new(state);
    let app = routes().with_state(service);
    for (operation, expected) in [("drill", DRILL), ("restore", RESTORE)] {
        let request = Request::builder()
            .method("POST")
            .uri(format!("/v1/admin/cloud-backup/sets/{SET}/{operation}"))
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some(expected)),
            "{operation}: {body}"
        );
    }

    let mut legacy = env.service.clone();
    legacy.writer_fence = WriterFence::disabled();
    let h = Handle::new(&legacy);
    assert_ne!(code(env.runtime.drill(&h, SET)), DRILL);
    assert_ne!(code(env.runtime.restore(&h, SET, admin.path())), RESTORE);
}

// ------------------------------------------- DD-009 S3 (d) runtime cuts

/// `setup_disposable` with its archive policy configured, and a handle.
fn configured(budget: Budget) -> (Env, AuthorityStore, Handle) {
    configured_as(budget, 5)
}

fn configured_as(budget: Budget, nonce: u8) -> (Env, AuthorityStore, Handle) {
    let (env, store) = setup_disposable_as(budget, nonce);
    let h = Handle::new(&env.service);
    env.runtime
        .configure(disposable_policy(budget.commits, budget.bytes), &h, BASE)
        .unwrap();
    (env, store, h)
}

pub(super) fn head(store: &AuthorityStore) -> Option<HeadRef> {
    store.read().unwrap().record.head
}

fn sequence(env: &Env) -> u64 {
    env.service
        .database
        .read()
        .unwrap()
        .as_ref()
        .unwrap()
        .sequence
}

/// One record written straight to the engine, through its meter.
pub(super) fn write(env: &Env, id: u64) -> crate::Result<()> {
    let mut owner = env.service.database.write().unwrap();
    owner
        .as_mut()
        .unwrap()
        .put(id, &[id as f32, 0.25, 1.0], b"s3")
}

#[track_caller]
fn refused(result: crate::Result<()>, expected: CommitRefusal) {
    let error = result.expect_err("the meter admitted the frame");
    assert_eq!(crate::commit_refusal(&error), Some(expected), "{error:?}");
}

/// DD-009 S3 (d), design 4.1 row 2, through the real router: until the
/// runtime confirms its first baseline head, the writer serves no data.
/// While the publication waits just before its head CAS, a tenant write, a
/// tenant read and `/ready` answer 503 `writer_archive_not_ready` and
/// nothing commits. Once the CAS lands and the runtime confirms it, the
/// same service admits all three.
#[tokio::test]
async fn disposable_no_data_before_the_runtimes_confirmed_first_head() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let (env, store, h) = configured(Budget {
        commits: 5,
        bytes: 1 << 20,
    });
    let router = crate::server::router(env.service.clone());
    let call = |method: &str, path: &str, body: &str| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let router = router.clone();
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, body["error"]["code"].as_str().map(str::to_owned))
        }
    };
    let probes = [
        ("PUT", "/v1/vectors/10", r#"{"vector":[1.0,0.5,-1.0]}"#),
        ("GET", "/v1/vectors/1", ""),
        ("GET", "/ready", ""),
    ];
    let c0 = sequence(&env);
    let (arrived, arriving) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    env.meta
        .hook(Op::Put, "vlite/prod/authority.json", move || {
            arrived.send(()).unwrap();
            released.recv().unwrap();
        });
    let publisher = {
        let (runtime, h) = (env.runtime.clone(), h.clone());
        std::thread::spawn(move || runtime.initial_base(&h))
    };
    arriving.recv().unwrap();
    for (method, path, body) in probes {
        assert_eq!(
            call(method, path, body).await,
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("writer_archive_not_ready".to_owned())
            ),
            "{method} {path}"
        );
    }
    assert!(head(&store).is_none());
    assert_eq!(sequence(&env), c0);
    release.send(()).unwrap();
    publisher.join().unwrap();
    let baseline = head(&store).unwrap();
    assert_eq!((baseline.sequence, baseline.index_sha256), (c0, None));
    // CR-S4-1b: the receipt that let the latch open names this baseline.
    let name = first_head_name("vlite/prod/", baseline.epoch);
    let written = decode_first_head(&env.meta.raw(&name).unwrap()).unwrap();
    assert_eq!(Some(written.head), head(&store));
    for (method, path, body) in probes {
        let (status, code) = call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {code:?}");
    }
    assert_eq!(sequence(&env), c0 + 1);
}

/// DD-009 S3 (d), design 3.2 step 2 and 4.1 rows 3, 4 and 12: a disposable
/// writer's initial base never skips because this runtime directory
/// published before; only this attempt's own confirmed baseline opens its
/// latch. A definite upload refusal records its error and keeps the latch
/// closed, and the next run by the same live claimant captures again and
/// opens it.
#[test]
fn disposable_initial_base_never_skips_and_retries_until_confirmed() {
    let (env, store, h) = configured(Budget {
        commits: 5,
        bytes: 1 << 20,
    });
    env.runtime
        .update(|loaded| {
            loaded.status.published = 3;
            loaded.status.last_set = Some("20250101T000000Z-0123456789abcdef".into());
        })
        .unwrap();
    env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
    env.runtime.initial_base(&h);
    let status = env.runtime.view().unwrap()["status"].clone();
    assert!(status["last_error"]["code"].is_string(), "{status}");
    assert_eq!(status["published"], 3);
    assert!(head(&store).is_none());
    assert_eq!(
        code(env.service.writer_fence.admit_mutation()),
        "writer_archive_not_ready"
    );
    assert!(!env.service.writer_fence.ready());
    env.runtime.initial_base(&h);
    let baseline = head(&store).unwrap();
    let status = env.runtime.view().unwrap()["status"].clone();
    assert_eq!(status["published"], 4);
    assert_eq!(status["last_set"], baseline.set_id);
    env.service.writer_fence.admit_mutation().unwrap();
    assert!(env.service.writer_fence.ready());
}

/// DD-009 S3 (d), design 4.1 rows 7-9: the first head opens the latch only
/// on its exact confirmation.
/// - A same-owner CAS conflict answers `writer_rebase_required` and leaves
///   the latch closed; the next run captures a new set, never replaying
///   the old one.
/// - A lost CAS response that reads back exactly opens it.
/// - A transfer during the publication fences the writer and never opens
///   it (a regression guard: the latch never opened before this slice).
#[test]
fn disposable_first_head_opens_only_on_its_exact_confirmation() {
    let budget = Budget {
        commits: 5,
        bytes: 1 << 20,
    };
    let (env, store, h) = configured(budget);
    let competing = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
    env.meta
        .hook(Op::Put, "vlite/prod/authority.json", move || {
            competing.barrier().unwrap();
        });
    assert_eq!(code(env.runtime.run_now(&h)), "writer_rebase_required");
    assert!(head(&store).is_none());
    assert_eq!(
        code(env.service.writer_fence.admit_mutation()),
        "writer_archive_not_ready"
    );
    let before = env.meta.names();
    let retry = env.runtime.run_now(&h).unwrap();
    let baseline = head(&store).unwrap();
    assert_eq!(retry["set_id"], baseline.set_id);
    assert!(
        !before.iter().any(|name| name.contains(&baseline.set_id)),
        "the retry replayed an earlier set"
    );
    env.service.writer_fence.admit_mutation().unwrap();

    let (env, store, h) = configured(budget);
    env.meta
        .fault(Op::Put, "vlite/prod/authority.json", Fault::After, 0, 1);
    env.runtime.run_now(&h).unwrap();
    assert!(head(&store).is_some());
    env.service.writer_fence.admit_mutation().unwrap();
    assert!(env.service.writer_fence.ready());

    let (env, store, h) = configured(budget);
    let transfer = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
    env.data.hook(Op::Put, "/objects/", move || {
        let observed = transfer.read().unwrap();
        transfer
            .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
            .unwrap();
    });
    assert_eq!(
        code(env.runtime.run_now(&h)),
        "writer_authority_unavailable"
    );
    assert!(head(&store).is_none());
    assert_eq!(env.service.writer_fence.state(), FenceState::Fenced);
    assert!(!env.service.writer_fence.ready());
    assert_eq!(
        code(env.service.writer_fence.admit_mutation()),
        "writer_authority_unavailable"
    );
}

/// DD-009 S3 (d), design 3.2 and 3.3: a disposable writer without a known
/// archived position archives only by a new confirmed snapshot. Before its
/// first baseline the archive cycle publishes one, where a legacy HA
/// writer answers `pitr_baseline_missing`. After an unknown mark it takes a
/// new set instead of a checkpoint, and that set's receipt makes the
/// position known again.
#[test]
fn disposable_archive_cycle_takes_a_snapshot_until_the_position_is_known() {
    let (env, store, h) = configured(Budget {
        commits: 5,
        bytes: 1 << 20,
    });
    let c0 = sequence(&env);
    let first = env.runtime.archive_now(&h).unwrap();
    let baseline = head(&store).unwrap();
    assert_eq!(first["set_id"], baseline.set_id);
    assert_eq!((baseline.sequence, baseline.index_sha256), (c0, None));
    env.service.writer_fence.admit_mutation().unwrap();
    write(&env, 10).unwrap();
    env.service
        .writer_fence
        .mark_archive_unknown("test_unknown");
    assert_eq!(
        code(env.service.writer_fence.admit_mutation()),
        "writer_archive_position_unknown"
    );
    env.runtime.archive_now(&h).unwrap();
    let next = head(&store).unwrap();
    assert_ne!(next.set_id, baseline.set_id);
    assert_eq!((next.sequence, next.index_sha256), (c0 + 1, None));
    env.service.writer_fence.admit_mutation().unwrap();
}

/// DD-009 S3 (d), design 4.2 row 307: a receipt releases exactly its cut,
/// never the live position. A write the meter admits after the cut (here
/// while the first object uploads, before the head CAS) stays charged, for
/// a checkpoint and for a later snapshot alike.
#[test]
fn disposable_cut_receipt_releases_only_captured_bytes() {
    for snapshot in [false, true] {
        let (env, store, h) = configured(Budget {
            commits: 2,
            bytes: 1 << 30,
        });
        env.runtime.initial_base(&h);
        let c0 = sequence(&env);
        write(&env, 10).unwrap();
        let database = env.service.database.clone();
        env.data.hook(Op::Put, "/objects/", move || {
            let mut owner = database.write().unwrap();
            owner
                .as_mut()
                .unwrap()
                .put(11, &[11.0, 0.25, 1.0], b"after-cut")
                .unwrap();
        });
        if snapshot {
            env.runtime.run_now(&h).unwrap();
        } else {
            env.runtime.archive_now(&h).unwrap();
        }
        let archived = head(&store).unwrap();
        assert_eq!(archived.sequence, c0 + 1, "{snapshot}");
        assert_eq!(archived.index_sha256.is_none(), snapshot);
        write(&env, 12).unwrap();
        refused(write(&env, 13), CommitRefusal::UnarchivedBudgetExceeded);
        assert_eq!(sequence(&env), c0 + 3, "{snapshot}");
    }
}

// ------------------------------- DD-009 S3 (d) first-head fault barriers

/// Generous: a loaded full-lib run can hold a first-head worker for more
/// than ten seconds before it reaches its barrier. Only a failing run waits
/// this long.
const BARRIER_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Arms `barrier` at `site` for one arrival and disarms it when dropped, so
/// a failing assertion never leaves a run parked (a parked blocking task
/// would also stall the test runtime's shutdown).
struct Armed(&'static str, Barrier, Site);

impl Armed {
    fn new(run: &'static str, barrier: Barrier, site: &Site) -> Self {
        barrier::arm(run, barrier, site.clone(), 1).unwrap();
        Self(run, barrier, site.clone())
    }
}

impl Drop for Armed {
    fn drop(&mut self) {
        barrier::disarm(self.0, self.1, &self.2);
    }
}

/// `initial_base` on its own thread, as S2d's post-bind first-head worker
/// runs it.
fn first_head_worker(env: &Env, h: &Handle) -> std::thread::JoinHandle<()> {
    let (runtime, h) = (env.runtime.clone(), h.clone());
    std::thread::spawn(move || runtime.initial_base(&h))
}

/// The baseline-confirmed events the process-wide log holds for `attempt`
/// (its nonce in hex) after the entry `since`.
fn baseline_events(attempt: &str, since: u64) -> usize {
    attempt_events(attempt, since)
        .iter()
        .filter(|event| *event == "writer_archive_baseline_confirmed")
        .count()
}

/// The S3 events the process-wide log holds for `attempt` after the entry
/// `since`, in order.
fn attempt_events(attempt: &str, since: u64) -> Vec<String> {
    let (entries, ..) = logs::buffer().snapshot();
    entries
        .iter()
        .filter(|entry| entry.seq > since && entry.fields["attempt_prefix"] == attempt[..8])
        .filter_map(|entry| entry.fields["event"].as_str().map(str::to_owned))
        .collect()
}

/// DD-009 S3 (d), D-S8-1 and coordinator decision 22(d), S2 interface
/// section 9 steps 11-13. The runtime's first-head path pauses at
/// `after-claim-before-first-head` before it takes the run slot: no head is
/// at the authority, data is refused and the slot is free for an exact
/// archive trigger. It pauses at `after-first-head-before-ready` once this
/// attempt's first head is at the authority but before its receipt reaches
/// the latch: data is still refused, `/ready` is false, nothing was
/// confirmed and no first-head receipt is written (CR-S4-1b). Released, the
/// receipt naming that head is written, and only then does the latch open,
/// with one baseline-confirmed event. Later heads reach neither barrier.
#[test]
fn disposable_first_head_barriers_pause_exactly_on_the_first_head_path() {
    const RUN: &str = "s3-d-first-head";
    let both = [
        Barrier::AfterClaimBeforeFirstHead,
        Barrier::AfterFirstHeadBeforeReady,
    ];
    let (env, store, h) = configured_as(
        Budget {
            commits: 5,
            bytes: 1 << 20,
        },
        0xd7,
    );
    let fence = &env.service.writer_fence;
    let site = fence.first_head_site().unwrap();
    assert_eq!(
        (site.tenant.as_str(), site.epoch, site.request.as_deref()),
        ("runtime", fence.epoch().unwrap(), None)
    );
    assert_eq!(site.attempt, "d7".repeat(16));
    let receipt_name = first_head_name("vlite/prod/", site.epoch);
    let (_, _, _, since) = logs::buffer().snapshot();
    let armed = both.map(|barrier| Armed::new(RUN, barrier, &site));
    let worker = first_head_worker(&env, &h);
    barrier::wait_arrival(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    assert!(head(&store).is_none());
    assert_eq!(code(fence.admit_mutation()), "writer_archive_not_ready");
    drop(env.runtime.try_busy().unwrap());
    barrier::release(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    barrier::wait_arrival(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    let first = head(&store).unwrap();
    assert_eq!(
        (first.epoch, first.index_sha256.as_deref()),
        (site.epoch, None)
    );
    assert_eq!(code(fence.admit_mutation()), "writer_archive_not_ready");
    assert!(!fence.ready());
    assert_eq!(code(env.runtime.try_busy().map(drop)), "cloud_backup_busy");
    assert_eq!(baseline_events(&site.attempt, since), 0);
    assert_eq!(env.meta.raw(&receipt_name), None);
    barrier::release(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    worker.join().unwrap();
    fence.admit_mutation().unwrap();
    assert!(fence.ready());
    assert_eq!(baseline_events(&site.attempt, since), 1);
    let written = decode_first_head(&env.meta.raw(&receipt_name).unwrap()).unwrap();
    assert_eq!(written.head, first);
    let events = attempt_events(&site.attempt, since);
    let at = |event: &str| events.iter().position(|seen| seen == event);
    assert!(
        at("writer_first_head_published") < at("writer_archive_baseline_confirmed")
            && at("writer_first_head_published").is_some(),
        "{events:?}"
    );
    // The latch is open: a later head reaches neither barrier.
    assert!(fence.first_head_site().is_none());
    drop(armed);
    let _armed = both.map(|barrier| Armed::new(RUN, barrier, &site));
    let worker = first_head_worker(&env, &h);
    for barrier in both {
        let short = std::time::Duration::from_millis(200);
        if barrier::wait_arrival(RUN, barrier, &site, short).is_ok() {
            barrier::disarm(RUN, barrier, &site);
            panic!("{barrier:?} paused a later head");
        }
    }
    worker.join().unwrap();
    for barrier in both {
        assert!(barrier::disarm(RUN, barrier, &site), "{barrier:?}");
    }
    assert_ne!(head(&store).unwrap().set_id, first.set_id);
}

/// DD-009 S3 (d), coordinator decisions 22(d) and 9.3: a receipt confirms
/// only this exact attempt's ownership. When the authority moves to E+1
/// after this attempt's first head landed but before its receipt reached
/// the latch, the confirmation fails its authority check: the writer is
/// fenced, the latch never opens and no baseline-confirmed event appears
/// for the attempt.
#[test]
fn disposable_first_head_receipt_after_a_transfer_never_opens_the_latch() {
    const RUN: &str = "s3-d-transfer";
    let (env, store, h) = configured_as(
        Budget {
            commits: 5,
            bytes: 1 << 20,
        },
        0xd8,
    );
    let fence = &env.service.writer_fence;
    let site = fence.first_head_site().unwrap();
    let (_, _, _, since) = logs::buffer().snapshot();
    let _armed = Armed::new(RUN, Barrier::AfterFirstHeadBeforeReady, &site);
    let worker = first_head_worker(&env, &h);
    barrier::wait_arrival(RUN, Barrier::AfterFirstHeadBeforeReady, &site, BARRIER_WAIT).unwrap();
    assert_eq!(head(&store).unwrap().epoch, site.epoch);
    let observed = store.read().unwrap();
    store
        .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
        .unwrap();
    barrier::release(RUN, Barrier::AfterFirstHeadBeforeReady, &site, BARRIER_WAIT).unwrap();
    worker.join().unwrap();
    assert_eq!(fence.state(), FenceState::Fenced);
    assert!(!fence.ready());
    for refused in [fence.admit_mutation(), fence.admit_read()] {
        assert_eq!(code(refused), "writer_authority_unavailable");
    }
    assert_eq!(
        env.runtime.view().unwrap()["status"]["last_error"]["code"],
        "writer_authority_unavailable"
    );
    assert_eq!(baseline_events(&site.attempt, since), 0);
}

/// DD-009 S3 (d), D-S8-1 and coordinator decision 22(d): the set protocol's
/// frozen barriers at a disposable writer's site, for its first head and
/// for a checkpoint alike.
/// - `after-upload-before-response` pauses once the payload is uploaded,
///   before publication is authorized again: nothing is published, and the
///   head, the latch and the archived position are unchanged.
/// - `before-head-cas` pauses immediately before the conditional head write.
///   That write keeps the observation captured before the uploads, so an
///   authority write during the pause makes it fail
///   (`writer_rebase_required`) instead of being retried with a newer
///   observation, and the latch stays closed.
#[test]
fn disposable_set_protocol_barriers_pause_before_the_head_moves() {
    const RUN: &str = "s3-d-set-protocol";
    let both = [Barrier::AfterUploadBeforeResponse, Barrier::BeforeHeadCas];
    let (env, store, h) = configured_as(
        Budget {
            commits: 5,
            bytes: 1 << 20,
        },
        0xd9,
    );
    let fence = &env.service.writer_fence;
    let site = fence.barrier_site().unwrap();
    let names = |part: &str| {
        env.data
            .names()
            .into_iter()
            .filter(|name| name.contains(part))
            .count()
    };
    let armed = both.map(|barrier| Armed::new(RUN, barrier, &site));
    let worker = first_head_worker(&env, &h);
    barrier::wait_arrival(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    assert!(head(&store).is_none());
    assert_eq!((names("/objects/"), names("manifest.json")), (2, 0));
    assert_eq!(code(fence.admit_mutation()), "writer_archive_not_ready");
    barrier::release(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    barrier::wait_arrival(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    assert!(head(&store).is_none());
    assert_eq!(names("manifest.json"), 1);
    // The final ownership check already ran: after the pause only the CAS
    // and the failure's own revalidation (`Handle::ha_error`) run.
    let checks = fence.measurements().count;
    store.barrier().unwrap();
    barrier::release(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    worker.join().unwrap();
    assert_eq!(fence.measurements().count, checks + 1);
    assert!(head(&store).is_none());
    assert_eq!(
        env.runtime.view().unwrap()["status"]["last_error"]["code"],
        "writer_rebase_required"
    );
    assert_eq!(code(fence.admit_mutation()), "writer_archive_not_ready");
    env.runtime.initial_base(&h);
    let baseline = head(&store).unwrap();
    fence.admit_mutation().unwrap();
    // A checkpoint pauses after its segment, bundle and index uploads, then
    // before its CAS; the head and the archived position move only after.
    write(&env, 10).unwrap();
    let objects = names("/objects/");
    drop(armed);
    let _armed = both.map(|barrier| Armed::new(RUN, barrier, &site));
    let worker = {
        let (runtime, h) = (env.runtime.clone(), h.clone());
        std::thread::spawn(move || runtime.archive_now(&h).map(drop))
    };
    barrier::wait_arrival(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    assert_eq!(head(&store).unwrap(), baseline);
    assert_eq!(names("/objects/"), objects + 3);
    let uploaded = fence.measurements().count;
    barrier::release(RUN, both[0], &site, BARRIER_WAIT).unwrap();
    barrier::wait_arrival(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    assert_eq!(head(&store).unwrap(), baseline);
    // One ownership check (the final authorization) between the two pauses,
    // and after the CAS only the receipt's revalidation.
    let checks = fence.measurements().count;
    assert_eq!(checks, uploaded + 1);
    barrier::release(RUN, both[1], &site, BARRIER_WAIT).unwrap();
    worker.join().unwrap().unwrap();
    assert_eq!(fence.measurements().count, checks + 1);
    let checkpoint = head(&store).unwrap();
    assert_eq!(
        (
            checkpoint.set_id.as_str(),
            checkpoint.sequence,
            checkpoint.index_sha256.is_some()
        ),
        (baseline.set_id.as_str(), baseline.sequence + 1, true)
    );
}

/// DD-009 S3 (d), coordinator decision 22(a): the S7 A01 oracle through the
/// whole router, with the cloud runtime installed as an archive policy
/// installs it (no admin directory), for a disposable writer claimed at E
/// before its own receipt.
/// - The exact `GET /v1/admin/cloud-backup` answers 200 with its status.
/// - Tenant reads and writes, search, the database view, the set listing
///   and `/ready` answer 503 `writer_archive_not_ready` with the E header;
///   health and diagnostics answer 200.
/// - A wrong method or path gets neither exemption.
/// - The exact `POST /v1/admin/cloud-backup/run` is admitted on ownership.
///   While its first head waits to reach the latch nothing opens; it answers
///   201 once that head is confirmed, and data is served from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disposable_a01_admits_only_the_exact_run_and_status_before_its_receipt() {
    use axum::{
        body::Body,
        http::{HeaderMap, Request},
    };
    use tower::ServiceExt;
    const RUN: &str = "/v1/admin/cloud-backup/run";
    const STATUS: &str = "/v1/admin/cloud-backup";
    const BARRIER_RUN: &str = "s3-d-a01";
    let (env, store, _) = configured_as(
        Budget {
            commits: 5,
            bytes: 1 << 20,
        },
        0xa1,
    );
    let epoch = env.service.writer_fence.epoch().unwrap().to_string();
    let site = env.service.writer_fence.first_head_site().unwrap();
    let mut service = env.service.clone();
    let state = admin::AdminState::default();
    let _ = state.cloud.set(env.runtime.clone());
    service.admin = Arc::new(state);
    let router = crate::server::configured_routes(service);
    let call = |method: &str, path: &str, body: &str| {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let router = router.clone();
        async move {
            let response = router.oneshot(request).await.unwrap();
            let status = response.status();
            let headers = response.headers().clone();
            let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, headers, body)
        }
    };
    let refused = |(status, headers, body): (StatusCode, HeaderMap, Value), what: &str| {
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("writer_archive_not_ready")
            ),
            "{what}: {body}"
        );
        assert_eq!(headers["x-vlite-epoch"], epoch.as_str(), "{what}");
    };
    let status_view = |(status, _, body): (StatusCode, HeaderMap, Value)| {
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["policy"]["disposable_writer"], budget(5, 1 << 20));
        body
    };
    let data = [
        ("PUT", "/v1/vectors/10", r#"{"vector":[1.0,0.5,-1.0]}"#),
        ("GET", "/v1/vectors/1", ""),
        ("POST", "/v1/search", r#"{"vector":[1.0,0.5,-1.0],"k":1}"#),
        ("GET", "/v1/database", ""),
        ("GET", "/v1/admin/cloud-backup/sets", ""),
        ("GET", "/ready", ""),
    ];
    let wrong = [
        ("GET", RUN),
        ("PUT", RUN),
        ("POST", "/v1/admin/cloud-backup/run/"),
        ("POST", STATUS),
        ("GET", "/v1/admin/cloud-backup/"),
    ];
    let c0 = sequence(&env);
    let view = status_view(call("GET", STATUS, "").await);
    assert_eq!(view["status"]["published"], 0);
    for (method, path, body) in data.into_iter().chain(wrong.map(|(m, p)| (m, p, ""))) {
        refused(call(method, path, body).await, &format!("{method} {path}"));
    }
    for path in ["/health", "/metrics", "/v1/admin/serve-status"] {
        let (status, headers, body) = call("GET", path, "").await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert_eq!(headers["x-vlite-epoch"], epoch.as_str(), "{path}");
    }
    // The exact trigger is admitted; while its first head waits for the
    // latch, nothing opens.
    let _armed = Armed::new(BARRIER_RUN, Barrier::AfterFirstHeadBeforeReady, &site);
    let pending = tokio::spawn(call("POST", RUN, ""));
    let parked = site.clone();
    tokio::task::spawn_blocking(move || {
        barrier::wait_arrival(
            BARRIER_RUN,
            Barrier::AfterFirstHeadBeforeReady,
            &parked,
            BARRIER_WAIT,
        )
    })
    .await
    .unwrap()
    .unwrap();
    let first = head(&store).unwrap();
    status_view(call("GET", STATUS, "").await);
    for (method, path, body) in data {
        refused(
            call(method, path, body).await,
            &format!("pending: {method} {path}"),
        );
    }
    assert_eq!(sequence(&env), c0);
    let parked = site.clone();
    tokio::task::spawn_blocking(move || {
        barrier::release(
            BARRIER_RUN,
            Barrier::AfterFirstHeadBeforeReady,
            &parked,
            BARRIER_WAIT,
        )
    })
    .await
    .unwrap()
    .unwrap();
    let (status, _, body) = pending.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["set_id"], first.set_id.as_str());
    for (method, path, body) in data {
        let (status, _, response) = call(method, path, body).await;
        assert!(status.is_success(), "{method} {path}: {status} {response}");
    }
    assert_eq!(sequence(&env), c0 + 1);
}

// --------------------------- DD-009 S6 slice B: quarantine-only collection

/// The startup attempt `[nonce; 16]` of a claim at epoch 1, as S2 hands it
/// to the attempt's archive runtime.
fn attempt_identity(nonce: u8) -> AttemptIdentity {
    AttemptIdentity {
        installation_id: INSTALLATION_ID.into(),
        scope_id: "runtime".into(),
        lineage: "0123456789abcdef".into(),
        target: serde_json::from_value(target()).unwrap(),
        epoch: 1,
        writer_id: "ab".repeat(16),
        attempt: AttemptNonce::new([nonce; 16]),
    }
}

/// A connector for a runtime that must never reach a store.
fn unconnected() -> Connector {
    Box::new(|_: &Target| panic!("not connected"))
}

/// Every object of the runtime's stores and its bytes.
fn contents_of(env: &Env) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    for (store, memory) in [("meta", &env.meta), ("data", &env.data)] {
        for name in memory.names() {
            all.insert(format!("{store} {name}"), memory.raw(&name).unwrap());
        }
    }
    all
}

/// The ids of the target's sets still in `staging`.
fn staging_sets(env: &Env) -> Vec<String> {
    let listing = env.runtime.list().unwrap();
    listing["sets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|set| set["record"]["state"] == "staging")
        .map(|set| set["set_id"].as_str().unwrap().to_owned())
        .collect()
}

/// A run whose manifest upload is refused leaves an unpublished `staging`
/// set: debris that any collection pass past its grace period deletes.
fn orphaned_run(env: &Env, h: &Handle) -> String {
    env.data
        .fault(Op::Put, "manifest.json", Fault::Refuse, 0, 1);
    assert!(env.runtime.run_now(h).is_err());
    let orphans = staging_sets(env);
    assert_eq!(orphans.len(), 1, "{orphans:?}");
    orphans[0].clone()
}

/// DD-009 S6 slice B (decision 24(h)): a disposable writer never collects,
/// at the runtime or at the route, whatever its policy says about
/// retention (omitted, false, or a true that slipped past validation). It
/// refuses first, so the pass neither connects nor records or audits a
/// collection, and its debris, an orphan made collectable at once by a zero
/// grace period that also bypasses validation, is kept.
#[tokio::test]
async fn disposable_writer_never_collects() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let (env, _, h) = configured(Budget {
        commits: 5,
        bytes: 1 << 20,
    });
    let orphan = orphaned_run(&env, &h);
    let before = contents_of(&env);
    let mut service = env.service.clone();
    let state = admin::AdminState::default();
    let _ = state.cloud.set(env.runtime.clone());
    service.admin = Arc::new(state);
    let app = routes().with_state(service);
    for retention in [None, Some(false), Some(true)] {
        env.runtime
            .update(|loaded| {
                let policy = loaded.policy.as_mut().unwrap();
                if let Some(enabled) = retention {
                    policy.retention_enabled = enabled;
                }
                policy.orphan_grace_hours = 0;
            })
            .unwrap();
        let error = env.runtime.collect(&h).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "cloud_backup_collection_disabled"),
            "{retention:?}"
        );
        let request = Request::builder()
            .method("POST")
            .uri("/v1/admin/cloud-backup/collect")
            .body(Body::empty())
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (
                StatusCode::CONFLICT,
                Some("cloud_backup_collection_disabled")
            ),
            "{retention:?}: {body}"
        );
        assert_eq!(contents_of(&env), before, "{retention:?}");
    }
    let status = env.runtime.view().unwrap()["status"].clone();
    assert!(status["last_collection"].is_null(), "{status}");
    assert_eq!(staging_sets(&env), [orphan]);
}

/// DD-009 S6 slice B: a disposable writer's runs, manual or scheduled, never
/// collect or drill after they publish, even under a policy that asks for
/// both (retention on, no grace period, a drill every run). A plain
/// writer's run over the same debris does collect it, so the debris is
/// collectable and the disposable runs keep it only because they refuse.
#[test]
fn disposable_runs_never_collect_or_drill() {
    for disposable in [true, false] {
        let (env, h) = if disposable {
            let (env, _, h) = configured(Budget {
                commits: 5,
                bytes: 1 << 20,
            });
            (env, h)
        } else {
            let env = setup();
            let h = Handle::new(&env.service);
            env.runtime.configure(archiving(), &h, BASE).unwrap();
            (env, h)
        };
        let orphan = orphaned_run(&env, &h);
        let names = |env: &Env| {
            let mut names = env.meta.names();
            names.extend(env.data.names());
            names
        };
        let before = names(&env);
        env.runtime
            .update(|loaded| {
                let policy = loaded.policy.as_mut().unwrap();
                policy.retention_enabled = true;
                policy.orphan_grace_hours = 0;
                policy.drill_every = if disposable { 1 } else { 0 };
            })
            .unwrap();
        let manual = env.runtime.run_now(&h).unwrap();
        if !disposable {
            assert_eq!(manual["collection"]["ok"], true, "{manual}");
            assert_eq!(
                manual["collection"]["result"]["orphans_deleted"],
                json!([orphan]),
                "{manual}"
            );
            continue;
        }
        let scheduled = env.runtime.cycle(&h, true).unwrap();
        for report in [&manual, &scheduled] {
            assert!(report["set_id"].is_string(), "{report}");
            assert!(report["collection"].is_null(), "{report}");
            assert!(report["drill"].is_null(), "{report}");
        }
        let after = names(&env);
        let lost: Vec<_> = before.iter().filter(|name| !after.contains(name)).collect();
        assert!(lost.is_empty(), "deleted: {lost:?}");
        assert_eq!(staging_sets(&env), [orphan]);
        let status = env.runtime.view().unwrap()["status"].clone();
        assert!(status["last_collection"].is_null(), "{status}");
        assert!(status["last_drill"].is_null(), "{status}");
    }
}

/// DD-009 S6 slice B: the target's own marker refuses a collector that runs
/// for another server, here a plain writer whose policy points at a
/// `disposable-v1` target. The refusal is that runtime's recorded
/// collection outcome, and the target's debris is kept.
#[test]
fn a_plain_writer_never_collects_a_managed_target() {
    let env = setup();
    let h = Handle::new(&env.service);
    env.runtime.configure(archiving(), &h, BASE).unwrap();
    let orphan = orphaned_run(&env, &h);
    AuthorityStore::new(env.meta.clone(), "vlite/prod/".into())
        .create_profiled(
            INSTALLATION_ID,
            "runtime",
            "0123456789abcdef",
            Some(WriterProfile::DisposableV1),
        )
        .unwrap();
    env.runtime
        .update(|loaded| loaded.policy.as_mut().unwrap().orphan_grace_hours = 0)
        .unwrap();
    let before = contents_of(&env);
    let error = env.runtime.collect(&h).unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "cloud_backup_collection_disabled")
    );
    assert_eq!(contents_of(&env), before);
    let status = env.runtime.view().unwrap()["status"].clone();
    assert_eq!(status["last_collection"]["ok"], false, "{status}");
    assert_eq!(
        status["last_collection"]["error"]["code"], "cloud_backup_collection_disabled",
        "{status}"
    );
    assert_eq!(staging_sets(&env), [orphan]);
}

/// DD-009 S6 slice B: a disposable writer's archive runtime opens only on
/// its startup attempt's own fresh `backup-state` directory (S2 interface
/// section 4). An absent directory is created; an empty one is used. One
/// holding anything, such as a retained predecessor's staging download,
/// state or installation, refuses startup and is kept byte for byte, where
/// the legacy opening clears leftover staging.
#[test]
fn disposable_runtime_opens_only_a_fresh_attempt_directory() {
    let root = tempfile::tempdir().unwrap();
    let attempt = attempt_identity(0x6b);
    let absent = root.path().join("absent");
    let runtime = Runtime::open_attempt(absent.clone(), &attempt).unwrap();
    assert!(runtime.staging().is_dir());
    assert!(runtime.view().unwrap()["policy"].is_null());
    let empty = root.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    Runtime::open_attempt_with(empty, &attempt, unconnected()).unwrap();
    let retained: [(&str, &[u8]); 3] = [
        ("staging/fetch-1/database.vlite", b"payload"),
        ("state.json", b"{}"),
        ("installation-id", b"0123456789abcdef"),
    ];
    for (n, (leaf, bytes)) in retained.into_iter().enumerate() {
        let dir = root.path().join(format!("retained-{n}"));
        let file = dir.join(leaf);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
        let error = Runtime::open_attempt_with(dir.clone(), &attempt, unconnected())
            .err()
            .unwrap_or_else(|| panic!("{leaf}: opened"));
        assert!(
            error.to_string().contains("writer_archive_state_not_fresh"),
            "{leaf}: {error}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{leaf}");
    }
    let legacy = root.path().join("retained-0");
    Runtime::open_with(legacy.clone(), unconnected()).unwrap();
    assert!(!legacy.join("staging/fetch-1").exists());
}

/// Runs `operation` on its own thread with `barrier` armed at `site`, and
/// fails if it pauses there. A paused thread is released by the disarm.
fn never_pauses<T: Send + 'static>(
    run: &'static str,
    barrier: Barrier,
    site: &Site,
    operation: impl FnOnce() -> T + Send + 'static,
) -> T {
    let _armed = Armed::new(run, barrier, site);
    let worker = std::thread::spawn(operation);
    let deadline = std::time::Instant::now() + BARRIER_WAIT;
    while !worker.is_finished() {
        let poll = std::time::Duration::from_millis(20);
        if barrier::wait_arrival(run, barrier, site, poll).is_ok() {
            barrier::disarm(run, barrier, site);
            let _ = worker.join();
            panic!("{barrier:?} paused at {site:?}");
        }
        assert!(std::time::Instant::now() < deadline, "never finished");
    }
    worker.join().unwrap()
}

/// DD-009 D-S8-1 (decision 22(d), S2d routing): a disposable writer
/// attempt's runtime pauses at `before-backup-state-write` after its status
/// change is applied and encoded and before `state.json` is replaced. It
/// holds the state lock while parked, so only status reads wait. Released,
/// the file holds the change. A write that is refused (a status too large
/// to encode, or a fenced runtime) reaches nothing, and a legacy runtime has
/// no site.
#[test]
fn disposable_backup_state_write_pauses_before_the_state_file_is_replaced() {
    const RUN: &str = "s3-g-backup-state";
    const AT: Barrier = Barrier::BeforeBackupStateWrite;
    let root = tempfile::tempdir().unwrap();
    let attempt = attempt_identity(0x9b);
    let site = attempt.barrier_site(None);
    let dir = root.path().join("backup-state");
    let runtime =
        Arc::new(Runtime::open_attempt_with(dir.clone(), &attempt, unconnected()).unwrap());
    let state = dir.join(STATE);
    assert!(!state.exists());
    let armed = Armed::new(RUN, AT, &site);
    let writer = std::thread::spawn({
        let runtime = runtime.clone();
        move || runtime.update(|loaded| loaded.status.runs = 7)
    });
    barrier::wait_arrival(RUN, AT, &site, BARRIER_WAIT).unwrap();
    assert!(
        !state.exists(),
        "state.json was replaced before the barrier"
    );
    assert!(runtime.state.try_lock().is_err(), "the state lock is free");
    barrier::release(RUN, AT, &site, BARRIER_WAIT).unwrap();
    writer.join().unwrap().unwrap();
    drop(armed);
    let written: Value = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    assert_eq!(written["status"]["runs"], 7);
    let before = std::fs::read(&state).unwrap();
    let too_large = never_pauses(RUN, AT, &site, {
        let runtime = runtime.clone();
        move || {
            runtime.update(|loaded| {
                loaded.status.last_error = Some(LastError {
                    code: "x".into(),
                    message: "y".repeat(MAX_FILE as usize),
                })
            })
        }
    });
    assert_eq!(too_large.unwrap_err().code, state_too_large().code);
    runtime.state.lock().unwrap().fenced = true;
    let fenced = never_pauses(RUN, AT, &site, {
        let runtime = runtime.clone();
        move || runtime.update(|loaded| loaded.status.runs = 8)
    });
    assert_eq!(fenced.unwrap_err().code, closed().code);
    assert_eq!(std::fs::read(&state).unwrap(), before);
    let legacy = Arc::new(Runtime::open_with(root.path().join("legacy"), unconnected()).unwrap());
    never_pauses(RUN, AT, &site, move || {
        legacy.update(|loaded| loaded.status.runs = 1)
    })
    .unwrap();
}

/// `text` with every `"unix_ms":<digits>` set to 0: the clock is the only
/// byte a repeated legacy collection may change.
fn clockless(text: &str) -> String {
    const KEY: &str = "\"unix_ms\":";
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(KEY) {
        out.push_str(&rest[..at + KEY.len()]);
        out.push('0');
        rest = rest[at + KEY.len()..].trim_start_matches(|c: char| c.is_ascii_digit());
    }
    out.push_str(rest);
    out
}

/// DD-009 S6 slice B (decision 24(h)): a legacy runtime's collection keeps
/// its report, status and audit bytes. The goldens were captured from the
/// collector before slice B (`d7060fe3`), where this test passes unchanged;
/// only the clock and the orphan's random set id are masked.
#[test]
fn a_legacy_collection_keeps_its_report_status_and_audit_bytes() {
    let mut env = setup();
    let audit_dir = tempfile::tempdir().unwrap();
    let mut state = admin::AdminState::default();
    state.audit_log = Some(Arc::new(audit::Log::open(audit_dir.path()).unwrap()));
    env.service.admin = Arc::new(state);
    let h = Handle::new(&env.service);
    env.runtime.configure(archiving(), &h, BASE).unwrap();
    let orphan = orphaned_run(&env, &h);
    env.runtime
        .update(|loaded| loaded.policy.as_mut().unwrap().orphan_grace_hours = 0)
        .unwrap();
    let log = audit_dir.path().join("audit.jsonl");
    let start = std::fs::read_to_string(&log).unwrap().len();
    let masked = |text: &str| clockless(text).replace(&orphan, "ORPHAN");
    let report = env.runtime.collect(&h).unwrap();
    assert_eq!(
        masked(&serde_json::to_string(&report).unwrap()),
        LEGACY_REPORT
    );
    let status = &env.runtime.view().unwrap()["status"]["last_collection"];
    assert_eq!(
        masked(&serde_json::to_string(status).unwrap()),
        LEGACY_STATUS
    );
    let audit = std::fs::read_to_string(&log).unwrap();
    let audit: Vec<String> = audit[start..].lines().map(masked).collect();
    assert_eq!(audit, LEGACY_AUDIT);
    assert!(staging_sets(&env).is_empty());
}

/// The report, status and audit lines of that collection on `d7060fe3`.
const LEGACY_REPORT: &str = r#"{"ok":true,"result":{"decision":null,"deleted":[],"failures":[],"orphans_deleted":["ORPHAN"],"resumed":[],"skipped":[],"swept":[],"unreadable":[]},"retention_enabled":false,"unix_ms":0}"#;
const LEGACY_STATUS: &str = r#"{"ok":true,"result":{"decision":null,"deleted":{"count":0,"sample":[],"truncated":false},"failures":{"count":0,"sample":[],"truncated":false},"orphans_deleted":{"count":1,"sample":["ORPHAN"],"truncated":false},"resumed":{"count":0,"sample":[],"truncated":false},"skipped":{"count":0,"sample":[],"truncated":false},"swept":{"count":0,"sample":[],"truncated":false},"unreadable":{"count":0,"sample":[],"truncated":false}},"retention_enabled":false,"unix_ms":0}"#;
const LEGACY_AUDIT: &[&str] =
    &[r#"{"deleted":0,"event":"cloud_backup_collected","ok":true,"unix_ms":0}"#];

// ------------------------ DD-009 S7 hook item 5: the harness's archive poll

/// The budget of the archive poll tests' writers.
const POLL_BUDGET: Budget = Budget {
    commits: 5,
    bytes: 1 << 20,
};

/// A stand-in for the harness's control (`barrier::control`): a trigger the
/// test fires, an optional scripted control error, and every consume it
/// saw.
#[derive(Default)]
struct Trigger {
    pending: AtomicBool,
    error: Mutex<Option<String>>,
    seen: Mutex<Vec<Consumed>>,
    locks: Option<Locks>,
}

/// The service locks a probing stand-in checks at every consume, held
/// weakly: the runtime that holds the stand-in is held by that service.
struct Locks {
    ops: Weak<ops::Ops>,
    database: Weak<RwLock<Option<Database>>>,
}

impl Trigger {
    /// A trigger that also checks `env`'s service locks at every consume.
    fn probing(env: &Env) -> Self {
        let service = &env.service;
        Self {
            locks: Some(Locks {
                ops: Arc::downgrade(&service.ops),
                database: Arc::downgrade(&service.database),
            }),
            ..Self::default()
        }
    }

    fn fire(&self) {
        assert!(
            !self.pending.swap(true, Ordering::SeqCst),
            "already pending"
        );
    }

    fn pending(&self) -> bool {
        self.pending.load(Ordering::SeqCst)
    }

    fn fail(&self, error: Option<&str>) {
        *self.error.lock().unwrap() = error.map(str::to_owned);
    }

    fn seen(&self) -> Vec<Consumed> {
        self.seen.lock().unwrap().clone()
    }
}

/// One consume the stand-in saw: its site and, for a probing stand-in,
/// whether the ops worker's lock and the database lock were free and
/// whether the worker was already stopped.
#[derive(Clone, Debug)]
struct Consumed {
    site: Site,
    ops_free: bool,
    database_free: bool,
    stopped: bool,
}

impl ArchiveTrigger for Trigger {
    fn consume(&self, site: &Site) -> Result<bool, String> {
        let (ops_free, database_free, stopped) =
            self.locks.as_ref().map_or((true, true, false), |locks| {
                let ops = locks.ops.upgrade().expect("ops worker dropped");
                let database = locks.database.upgrade().expect("database dropped");
                let free = database.try_write().is_ok();
                (ops.lock_free(), free, ops.stopped())
            });
        self.seen.lock().unwrap().push(Consumed {
            site: site.clone(),
            ops_free,
            database_free,
            stopped,
        });
        match self.error.lock().unwrap().clone() {
            Some(error) => Err(error),
            None => Ok(self.pending.swap(false, Ordering::SeqCst)),
        }
    }
}

/// The archive runtime S2d builds for `env`'s disposable writer
/// (`Runtime::open_attempt`) under `root`, on `env`'s stores, with `trigger`
/// standing in for the harness's control. It is seeded and configured as
/// `configured_as` configures `env.runtime`, at the current time, so no
/// scheduled snapshot or checkpoint is due for a minute.
fn attempt_runtime(
    env: &Env,
    h: &Handle,
    root: &FilePath,
    nonce: u8,
    trigger: Arc<Trigger>,
) -> Arc<Runtime> {
    let (meta, data) = (env.meta.clone(), env.data.clone());
    let connector: Connector = Box::new(move |target: &Target| {
        Ok(Sets::new(
            meta.clone(),
            data.clone(),
            false,
            target.prefix.clone(),
        ))
    });
    let runtime = Runtime::open_attempt_with(
        root.join("backup-state"),
        &attempt_identity(nonce),
        connector,
    )
    .unwrap()
    .with_attempt_work(fake_port(
        &h.writer_fence
            .attempt()
            .expect("a disposable writer's fence"),
    ))
    .with_trigger(trigger);
    assert_eq!(runtime.site, h.writer_fence.barrier_site(), "attempt site");
    runtime.seed_installation(INSTALLATION_ID).unwrap();
    runtime
        .configure(
            disposable_policy(POLL_BUDGET.commits, POLL_BUDGET.bytes),
            h,
            now(),
        )
        .unwrap();
    Arc::new(runtime)
}

/// Waits for the archive cycle a poll started on its own thread.
fn join_cycle(runtime: &Runtime) {
    let cycle = runtime
        .operation
        .lock()
        .unwrap()
        .take()
        .expect("no archive cycle was started");
    cycle.join().unwrap();
}

/// DD-009 S7 hook item 5 (decision 22(d)): the poll consults the harness's
/// trigger at the attempt's site and does nothing while none is pending. A
/// pending trigger is consumed once and runs one real archive cycle on its
/// own thread, as a scheduled archive runs, holding the run slot until it
/// ends: before the first baseline, it publishes that baseline at C0 and
/// the latch opens on its confirmed receipt. The next poll finds nothing.
/// Without a control (or a stand-in), an attempt's runtime does not poll,
/// and a legacy runtime never consults a trigger.
#[test]
fn disposable_archive_trigger_runs_one_real_archive_cycle() {
    const RUN: &str = "s3-i5-trigger";
    const AT: Barrier = Barrier::AfterFirstHeadBeforeReady;
    let (env, store) = setup_disposable_as(POLL_BUDGET, 0xc1);
    let h = Handle::new(&env.service);
    let root = tempfile::tempdir().unwrap();
    let trigger = Arc::new(Trigger::default());
    let runtime = attempt_runtime(&env, &h, root.path(), 0xc1, trigger.clone());
    let site = h.writer_fence.barrier_site().unwrap();
    let first_head = h.writer_fence.first_head_site().unwrap();
    let c0 = sequence(&env);
    assert!(!runtime.poll_ha_archive(&h));
    assert!(runtime.operation.lock().unwrap().is_none());
    let parked = Armed::new(RUN, AT, &first_head);
    trigger.fire();
    assert!(runtime.poll_ha_archive(&h), "the trigger was not consumed");
    assert!(!trigger.pending());
    barrier::wait_arrival(RUN, AT, &first_head, BARRIER_WAIT).unwrap();
    assert_eq!(code(runtime.try_busy().map(drop)), "cloud_backup_busy");
    assert!(!runtime.poll_ha_archive(&h));
    assert!(!h.writer_fence.ready());
    barrier::release(RUN, AT, &first_head, BARRIER_WAIT).unwrap();
    join_cycle(&runtime);
    drop(parked);
    let baseline = head(&store).unwrap();
    assert_eq!(
        (baseline.sequence, baseline.index_sha256.clone()),
        (c0, None)
    );
    assert!(h.writer_fence.ready());
    assert_eq!(runtime.view().unwrap()["status"]["archive"]["runs"], 1);
    assert!(!runtime.poll_ha_archive(&h));
    assert!(runtime.operation.lock().unwrap().is_none());
    assert_eq!(head(&store), Some(baseline));
    let seen = trigger.seen();
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert!(seen.iter().all(|seen| seen.site == site), "{seen:?}");
    assert!(runtime.polls_ha_archive());

    let plain = Runtime::open_attempt_with(
        root.path().join("plain"),
        &attempt_identity(0xc1),
        unconnected(),
    )
    .unwrap();
    assert!(!plain.polls_ha_archive());
    assert!(!Arc::new(plain).poll_ha_archive(&h));

    let legacy_trigger = Arc::new(Trigger::default());
    legacy_trigger.fire();
    let legacy = Runtime::open_with(root.path().join("legacy"), unconnected())
        .unwrap()
        .with_trigger(legacy_trigger.clone());
    let legacy = Arc::new(legacy);
    assert!(!legacy.polls_ha_archive());
    assert!(!legacy.poll_ha_archive(&h));
    assert!(legacy_trigger.seen().is_empty());
    assert!(legacy_trigger.pending());
}

/// Hook core item 5: the poll takes the runtime's active and busy guards
/// before it consumes the trigger. While another operation holds the run
/// slot, the trigger is not consulted and stays pending; a later poll
/// consumes it and runs the cycle. Once the runtime shuts down, a trigger is
/// never consumed.
#[test]
fn a_busy_or_closed_runtime_leaves_the_archive_trigger_pending() {
    let (env, store) = setup_disposable_as(POLL_BUDGET, 0xc2);
    let h = Handle::new(&env.service);
    let root = tempfile::tempdir().unwrap();
    let trigger = Arc::new(Trigger::default());
    let runtime = attempt_runtime(&env, &h, root.path(), 0xc2, trigger.clone());
    trigger.fire();
    let busy = runtime.try_busy().unwrap();
    assert!(!runtime.poll_ha_archive(&h), "consumed while busy");
    assert!(trigger.pending());
    assert!(trigger.seen().is_empty(), "consulted while busy");
    drop(busy);
    assert!(
        runtime.poll_ha_archive(&h),
        "a later poll did not consume it"
    );
    join_cycle(&runtime);
    assert!(head(&store).is_some());
    trigger.fire();
    assert!(runtime.shutdown(std::time::Duration::from_secs(10)));
    assert!(!runtime.poll_ha_archive(&h), "consumed after shutdown");
    assert!(trigger.pending());
    assert_eq!(trigger.seen().len(), 1);
}

/// Hook core item 5: a control error takes the archive's existing error
/// path. It counts as a failed archive run, becomes the archive's last
/// error with code `ha_control_failed`, and is logged as
/// `cloud_backup_archive_failed`; the run slot is released. The same error
/// on the next poll is not recorded again (a poisoned control fails every
/// poll). A different error is, and so is the same one after a poll that
/// succeeded.
#[test]
fn a_control_error_takes_the_archive_error_path_once() {
    const POISONED: &str = "not_started: go gate is not open";
    const MISMATCH: &str = "attempt_mismatch: site was not announced by this server";
    let (env, store) = setup_disposable_as(POLL_BUDGET, 0xc3);
    let h = Handle::new(&env.service);
    let root = tempfile::tempdir().unwrap();
    let trigger = Arc::new(Trigger::default());
    let runtime = attempt_runtime(&env, &h, root.path(), 0xc3, trigger.clone());
    let (_, _, _, since) = logs::buffer().snapshot();
    let recorded = || {
        let archive = runtime.view().unwrap()["status"]["archive"].clone();
        let (entries, ..) = logs::buffer().snapshot();
        let logged = entries
            .iter()
            .filter(|entry| entry.seq > since)
            .filter(|entry| entry.fields["event"] == "cloud_backup_archive_failed")
            .filter(|entry| entry.fields["code"] == "ha_control_failed")
            .count();
        (
            archive["failures"].as_u64().unwrap_or(0),
            logged,
            archive["last_error"].clone(),
        )
    };
    trigger.fail(Some(POISONED));
    trigger.fire();
    assert!(!runtime.poll_ha_archive(&h));
    let (failures, logged, last) = recorded();
    assert_eq!((failures, logged), (1, 1), "{last}");
    assert_eq!(last["code"], "ha_control_failed");
    assert_eq!(last["message"], POISONED);
    drop(runtime.try_busy().expect("the run slot was kept"));
    assert!(!runtime.poll_ha_archive(&h));
    let (failures, logged, _) = recorded();
    assert_eq!(
        (failures, logged),
        (1, 1),
        "the repeated error was recorded"
    );
    trigger.fail(Some(MISMATCH));
    assert!(!runtime.poll_ha_archive(&h));
    let (failures, logged, last) = recorded();
    assert_eq!((failures, logged), (2, 2));
    assert_eq!(last["message"], MISMATCH);
    trigger.fail(None);
    assert!(runtime.poll_ha_archive(&h), "the pending trigger was lost");
    join_cycle(&runtime);
    assert!(head(&store).is_some());
    trigger.fail(Some(MISMATCH));
    assert!(!runtime.poll_ha_archive(&h));
    let (failures, logged, _) = recorded();
    assert_eq!((failures, logged), (3, 3), "the error after a success");
    assert_eq!(trigger.seen().len(), 5);
}

/// Hook core item 5 through the ops worker: with nothing scheduled due, the
/// worker still polls the trigger on every wake (every 500 ms at most), at
/// the attempt's site, with neither its own lock nor the database lock
/// held. A fired trigger is consumed by the next poll, and the cycle it
/// starts publishes the first baseline and opens the latch. Stopped while it
/// waits, the worker polls no more: `Service::close` stops it before the
/// archive runtime, so a late poll could start a cycle during shutdown.
#[test]
fn the_ops_worker_polls_the_archive_trigger_on_every_wake_outside_its_locks() {
    let (env, store) = setup_disposable_as(POLL_BUDGET, 0xc4);
    let h = Handle::new(&env.service);
    let root = tempfile::tempdir().unwrap();
    let trigger = Arc::new(Trigger::probing(&env));
    let runtime = attempt_runtime(&env, &h, root.path(), 0xc4, trigger.clone());
    let site = h.writer_fence.barrier_site().unwrap();
    env.service.ops.configure_cloud(runtime.clone(), h.clone());
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    wait("fewer than three idle polls", &|| trigger.seen().len() >= 3);
    assert!(runtime.view().unwrap()["status"]["archive"].is_null());
    assert!(head(&store).is_none() && !h.writer_fence.ready());
    trigger.fire();
    wait("the trigger never published the first baseline", &|| {
        h.writer_fence.ready()
    });
    assert!(!trigger.pending());
    assert!(head(&store).is_some());
    let seen = trigger.seen();
    assert!(
        seen.iter()
            .all(|seen| seen.site == site && seen.ops_free && seen.database_free),
        "{seen:?}"
    );
    // One more idle poll, then stop the worker while it waits for the next.
    let polls = trigger.seen().len();
    wait("no idle poll after the cycle", &|| {
        trigger.seen().len() > polls
    });
    std::thread::sleep(std::time::Duration::from_millis(100));
    env.service.ops.shutdown();
    let seen = trigger.seen();
    assert!(
        seen.iter().all(|seen| !seen.stopped),
        "a stopped worker polled: {seen:?}"
    );
    assert!(runtime.shutdown(std::time::Duration::from_secs(10)));
}

// ------------- DD-009 S3 (e): the archived position becomes unknown, and
// ------------- only a new confirmed snapshot recovers it

const AUTHORITY: &str = "vlite/prod/authority.json";

/// `configured_as` with a confirmed first baseline at C0 and then one write:
/// the archived position is known at C0, with one frame charged.
fn archived(budget: Budget, nonce: u8) -> (Env, AuthorityStore, Handle) {
    let (env, store, h) = configured_as(budget, nonce);
    env.runtime.initial_base(&h);
    assert!(env.service.writer_fence.ready());
    write(&env, 10).unwrap();
    (env, store, h)
}

/// A snapshot (`run_now`) or an archive checkpoint (`archive_now`).
fn archive(env: &Env, h: &Handle, snapshot: bool) -> Result<Value, ApiError> {
    if snapshot {
        env.runtime.run_now(h)
    } else {
        env.runtime.archive_now(h)
    }
}

#[track_caller]
fn position_unknown(env: &Env, what: &str) {
    let admitted = env.service.writer_fence.admit_mutation();
    assert_eq!(
        admitted.err().map(|error| error.code),
        Some("writer_archive_position_unknown"),
        "{what}"
    );
}

#[track_caller]
fn position_known(env: &Env, what: &str) {
    if let Err(error) = env.service.writer_fence.admit_mutation() {
        panic!("{what}: {} {}", error.code, error.message);
    }
}

/// The attempt `[nonce; 16]` in hex, as its events name it.
fn attempt_hex(nonce: u8) -> String {
    format!("{nonce:02x}").repeat(16)
}

/// The reason of every position-unknown event the process-wide log holds
/// for the attempt `[nonce; 16]`, in order.
fn unknown_reasons(nonce: u8) -> Vec<String> {
    let prefix = format!("{nonce:02x}").repeat(4);
    let (entries, ..) = logs::buffer().snapshot();
    entries
        .iter()
        .filter(|entry| {
            entry.fields["attempt_prefix"] == prefix.as_str()
                && entry.fields["event"] == "writer_archive_position_unknown"
        })
        .map(|entry| {
            entry.fields["unknown_reason"]
                .as_str()
                .unwrap_or("")
                .to_owned()
        })
        .collect()
}

/// Leaves the next publication's set record commit unconfirmed: once its
/// manifest exists, the record's Staging-to-Published write and the read
/// that would resolve it both have unknown outcomes, so the publication
/// fails before it ever tries its head CAS.
pub(super) fn unconfirmed_set_record(env: &Env) {
    let meta = env.meta.clone();
    env.data.hook(Op::Put, "/manifest.json", move || {
        meta.fault(Op::Put, "/record.json", Fault::Before, 0, 1);
        meta.fault(Op::Get, "/record.json", Fault::Before, 0, 1);
    });
}

/// Lands the next head CAS, then makes its readback unreadable: the CAS
/// outcome cannot be resolved (`writer_authority_unresolved`), though the
/// store holds the new head.
pub(super) fn unresolved_head_cas(env: &Env) {
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, AUTHORITY, move || {
        meta.fault(Op::Get, AUTHORITY, Fault::Before, 0, 1);
    });
    env.meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
}

/// Lands the next head CAS, and its readback shows that head under another
/// authority revision: a head that resembles the CAS but is not its exact
/// record (`writer_rebase_required`).
fn resembling_head_cas(env: &Env) {
    let meta = env.meta.clone();
    env.meta.hook(Op::Put, AUTHORITY, move || {
        let inner = meta.clone();
        meta.hook(Op::Get, AUTHORITY, move || {
            let mut record: Value = serde_json::from_slice(&inner.raw(AUTHORITY).unwrap()).unwrap();
            record["revision"] = json!("ef".repeat(16));
            inner.set_raw(AUTHORITY, &serde_json::to_vec(&record).unwrap());
        });
    });
    env.meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
}

/// DD-009 S3 (e), design 3.3 and 4.2 row 305, at the serving boundary. A
/// head CAS whose outcome cannot be resolved makes the archived position
/// unknown, though the store now holds the new head.
/// - A tenant write and `/ready` answer 503
///   `writer_archive_position_unknown`; reads stay served; the underlying
///   `writer_authority_unresolved` stays the run's recorded error.
/// - Neither cached status that reports all is well nor successful
///   periodic ownership rechecks clear it.
/// - The owner's archiver still runs, and only its new confirmed snapshot
///   recovers the position, with one recovery event.
///
/// For a checkpoint and for a snapshot.
#[tokio::test]
async fn disposable_unresolved_head_refuses_writes_until_a_new_confirmed_snapshot() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    const PUT: (&str, &str, &str) = ("PUT", "/v1/vectors/20", r#"{"vector":[1.0,0.5,-1.0]}"#);
    for (snapshot, nonce) in [(false, 0x42), (true, 0x43)] {
        let (env, store, h) = archived(
            Budget {
                commits: 5,
                bytes: 1 << 20,
            },
            nonce,
        );
        let router = crate::server::router(env.service.clone());
        let call = |(method, path, body): (&str, &str, &'static str)| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let router = router.clone();
            async move {
                let response = router.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                (status, body["error"]["code"].as_str().map(str::to_owned))
            }
        };
        let c1 = sequence(&env);
        let baseline = head(&store).unwrap();
        unresolved_head_cas(&env);
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "writer_authority_unresolved",
            "{snapshot}"
        );
        let landed = head(&store).unwrap();
        assert_ne!(landed, baseline, "{snapshot}");
        assert_eq!(landed.sequence, c1, "{snapshot}");
        let status = env.runtime.view().unwrap()["status"].clone();
        let cause = if snapshot {
            &status["last_error"]
        } else {
            &status["archive"]["last_error"]
        };
        assert_eq!(cause["code"], "writer_authority_unresolved", "{status}");
        env.runtime
            .update(|loaded| {
                let status = &mut loaded.status;
                status.published = 99;
                status.last_error = None;
                status.last_set = Some(landed.set_id.clone());
                let archive = status.archive.get_or_insert_with(Default::default);
                archive.last_error = None;
                archive.baseline_set = Some(landed.set_id.clone());
                archive.last_checkpoint_sequence = Some(landed.sequence);
            })
            .unwrap();
        let fence = env.service.writer_fence.clone();
        let checks = fence.measurements().count;
        let (stop, stopped) = tokio::sync::watch::channel(false);
        let recheck = tokio::spawn(crate::server::writer_authority::recheck_for_measurement(
            fence.clone(),
            std::time::Duration::from_millis(5),
            stopped,
        ));
        while fence.measurements().count < checks + 3 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        stop.send(true).unwrap();
        recheck.await.unwrap().unwrap();
        assert_eq!(fence.state(), FenceState::Serving);
        let refused = (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("writer_archive_position_unknown".to_owned()),
        );
        assert_eq!(call(PUT).await, refused, "{snapshot}");
        assert_eq!(call(("GET", "/ready", "")).await, refused, "{snapshot}");
        assert_eq!(
            call(("GET", "/v1/vectors/1", "")).await,
            (StatusCode::OK, None)
        );
        assert_eq!(sequence(&env), c1);
        let report = env.runtime.archive_now(&h).unwrap();
        let recovered = head(&store).unwrap();
        assert_eq!(report["set_id"], recovered.set_id.as_str());
        assert_ne!(recovered.set_id, landed.set_id);
        assert_eq!((recovered.sequence, recovered.index_sha256), (c1, None));
        assert_eq!(
            call(PUT).await,
            (StatusCode::NO_CONTENT, None),
            "{snapshot}"
        );
        assert_eq!(sequence(&env), c1 + 1);
        assert_eq!(unknown_reasons(nonce), ["head_unresolved"], "{snapshot}");
        let transitions: Vec<_> = attempt_events(&attempt_hex(nonce), 0)
            .into_iter()
            .filter(|event| event.starts_with("writer_archive_position"))
            .collect();
        assert_eq!(
            transitions,
            [
                "writer_archive_position_unknown",
                "writer_archive_position_recovered"
            ],
            "{snapshot}"
        );
    }
}

/// DD-009 S3 (e): only an unresolved head CAS makes the position unknown. A
/// publication whose set record commit cannot be confirmed fails with the
/// same 503 `writer_authority_unresolved`, but it never tried its head CAS:
/// the authority still names the archived position, which stays known.
#[test]
fn disposable_unconfirmed_set_record_keeps_the_archived_position() {
    let (env, store, h) = archived(
        Budget {
            commits: 5,
            bytes: 1 << 20,
        },
        0x44,
    );
    let baseline = head(&store).unwrap();
    unconfirmed_set_record(&env);
    assert_eq!(code(env.runtime.run_now(&h)), "writer_authority_unresolved");
    assert_eq!(head(&store).unwrap(), baseline);
    position_known(&env, "an unconfirmed set record");
    write(&env, 11).unwrap();
    assert!(unknown_reasons(0x44).is_empty());
}

/// DD-009 S3 (e), the coordinator's wire pin for the `publish_ha` change: a
/// legacy HA writer's publication whose set record commit cannot be
/// confirmed answers exactly as before, through the router. Same status
/// and body bytes, the same recorded error, and an untouched authority.
#[tokio::test]
async fn a_legacy_unconfirmed_set_record_answers_the_same_bytes() {
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;
    let (env, store) = super::tests::setup_ha();
    let mut service = env.service.clone();
    let state = admin::AdminState::default();
    let _ = state.cloud.set(env.runtime.clone());
    service.admin = Arc::new(state);
    let router = crate::server::configured_routes(service);
    let before = store.read().unwrap();
    unconfirmed_set_record(&env);
    let request = Request::post("/v1/admin/cloud-backup/run")
        .body(Body::empty())
        .unwrap();
    let response = router.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(
        std::str::from_utf8(&bytes).unwrap(),
        r#"{"error":{"code":"writer_authority_unresolved","message":"the writer authority update could not be confirmed"}}"#
    );
    assert_eq!(
        env.runtime.view().unwrap()["status"]["last_error"],
        json!({"code":"writer_authority_unresolved",
            "message":"the writer authority update could not be confirmed"})
    );
    assert_eq!(store.read().unwrap(), before);
}

/// DD-009 S3 (e), design 3.3: once a head CAS is confirmed, a receipt that
/// cannot be applied leaves the archived position unknown, because the
/// authority now names a head this attempt has not confirmed. The first
/// authority read after the CAS fails:
/// - in a snapshot's selected-head check;
/// - in a snapshot's confirmation;
/// - in a checkpoint's confirmation.
///
/// In the confirmations the fence turns AuthorityUnavailable. A successful
/// recheck restores ownership but not the position; only a new confirmed
/// snapshot recovers it.
#[test]
fn disposable_confirmed_head_without_its_receipt_makes_the_position_unknown() {
    for (snapshot, skip, nonce) in [(true, 0, 0x45), (true, 1, 0x46), (false, 0, 0x47)] {
        let what = format!("snapshot {snapshot}, authority reads passed {skip}");
        let (env, store, h) = archived(
            Budget {
                commits: 5,
                bytes: 1 << 20,
            },
            nonce,
        );
        let c1 = sequence(&env);
        let meta = env.meta.clone();
        env.meta.hook(Op::Put, AUTHORITY, move || {
            meta.fault(Op::Get, AUTHORITY, Fault::Refuse, skip, 1);
        });
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "writer_authority_unavailable",
            "{what}"
        );
        let landed = head(&store).unwrap();
        assert_eq!(landed.sequence, c1, "{what}");
        env.service.writer_fence.verify_before_commit().unwrap();
        assert_eq!(env.service.writer_fence.state(), FenceState::Serving);
        position_unknown(&env, &what);
        env.runtime.archive_now(&h).unwrap();
        let recovered = head(&store).unwrap();
        assert_ne!(recovered.set_id, landed.set_id, "{what}");
        assert_eq!((recovered.sequence, recovered.index_sha256), (c1, None));
        position_known(&env, &what);
        assert_eq!(unknown_reasons(nonce), ["receipt_unapplied"], "{what}");
    }
}

/// DD-009 S3 (e), design 3.3: a head that names no intact archive leaves no
/// archived position to continue. Its set's manifest is corrupt, or its
/// Published record is over the metadata bound (both `cloud_set_corrupt`,
/// the latter since CR-S5-8), or the head was rolled back from under the
/// writer (`pitr_baseline_missing`, an out-of-band mutation): the position
/// becomes unknown, and the next archive cycle takes a new snapshot instead
/// of failing checkpoints for good. That snapshot recovers even while the
/// old record stays oversized. A manifest that merely cannot be read keeps
/// the position, and the next checkpoint succeeds.
#[test]
fn disposable_unusable_archived_head_makes_the_position_unknown() {
    let budget = Budget {
        commits: 5,
        bytes: 1 << 20,
    };
    let (env, store, h) = archived(budget, 0x48);
    let baseline = head(&store).unwrap();
    let manifest = format!("vlite/prod/sets/{}/manifest.json", baseline.set_id);
    let mut bytes = env.data.raw(&manifest).unwrap();
    bytes[0] ^= 0xff;
    env.data.set_raw(&manifest, &bytes);
    assert_eq!(code(env.runtime.archive_now(&h)), "cloud_set_corrupt");
    position_unknown(&env, "a corrupt manifest at the head");
    env.runtime.archive_now(&h).unwrap();
    let recovered = head(&store).unwrap();
    assert_ne!(recovered.set_id, baseline.set_id);
    assert!(recovered.index_sha256.is_none());
    position_known(&env, "recovered from a corrupt manifest");
    assert_eq!(unknown_reasons(0x48), ["archive_head_unusable"]);

    // One byte over cloud_backup's META_MAX (1 MiB).
    let oversized = (1 << 20) + 1;
    let (env, store, h) = archived(budget, 0x50);
    let baseline = head(&store).unwrap();
    let record = format!("vlite/prod/sets/{}/record.json", baseline.set_id);
    env.meta.set_raw(&record, &vec![b'x'; oversized]);
    assert_eq!(code(env.runtime.archive_now(&h)), "cloud_set_corrupt");
    position_unknown(&env, "an oversized Published record at the head");
    env.runtime.archive_now(&h).unwrap();
    let recovered = head(&store).unwrap();
    assert_ne!(recovered.set_id, baseline.set_id);
    assert!(recovered.index_sha256.is_none());
    assert_eq!(
        env.meta.raw(&record).map(|bytes| bytes.len()),
        Some(oversized)
    );
    position_known(&env, "recovered from an oversized Published record");
    assert_eq!(unknown_reasons(0x50), ["archive_head_unusable"]);

    let (env, store, h) = archived(budget, 0x49);
    let mut record: Value = serde_json::from_slice(&env.meta.raw(AUTHORITY).unwrap()).unwrap();
    record["phase"] = json!("recovering");
    record["head"] = Value::Null;
    record["revision"] = json!("ab".repeat(16));
    env.meta
        .set_raw(AUTHORITY, &serde_json::to_vec(&record).unwrap());
    assert_eq!(code(env.runtime.archive_now(&h)), "pitr_baseline_missing");
    position_unknown(&env, "a head rolled back");
    env.runtime.archive_now(&h).unwrap();
    assert!(head(&store).unwrap().index_sha256.is_none());
    position_known(&env, "recovered from a rolled-back head");
    assert_eq!(unknown_reasons(0x49), ["archive_head_unusable"]);

    let (env, store, h) = archived(budget, 0x4a);
    let baseline = head(&store).unwrap();
    env.data.fault(
        Op::Get,
        &format!("sets/{}/manifest.json", baseline.set_id),
        Fault::Refuse,
        0,
        1,
    );
    assert_eq!(code(env.runtime.archive_now(&h)), "cloud_store_failed");
    position_known(&env, "an unreadable manifest");
    env.runtime.archive_now(&h).unwrap();
    let next = head(&store).unwrap();
    assert_eq!(
        (next.set_id.as_str(), next.sequence),
        (baseline.set_id.as_str(), baseline.sequence + 1)
    );
    assert!(next.index_sha256.is_some());
    assert!(unknown_reasons(0x4a).is_empty());
}

/// DD-009 S3 (e), design 3.3 and 4.1 row 11: a head CAS that loses keeps
/// the archived position only while the authority's head is still at it.
/// - A provisioning hold rewrites the same record
///   (`AuthorityStore::barrier`): `writer_rebase_required`, the position is
///   kept and the budget is unchanged.
/// - A head moved by this same writer and epoch to another sequence (out of
///   band here) names a position this attempt never confirmed.
/// - So does this CAS's own head read back under another revision: a head
///   that resembles the CAS is not its confirmation.
///
/// Both make the position unknown until a new confirmed snapshot. For a
/// checkpoint and for a snapshot.
#[test]
fn disposable_lost_head_cas_keeps_the_position_only_at_an_unmoved_head() {
    let budget = Budget {
        commits: 2,
        bytes: 1 << 20,
    };
    for (snapshot, nonces) in [(false, [0x4b, 0x4c, 0x4d]), (true, [0x4e, 0x4f, 0x56])] {
        let (env, store, h) = archived(budget, nonces[0]);
        let baseline = head(&store).unwrap();
        let holder = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
        env.meta.hook(Op::Put, AUTHORITY, move || {
            holder.barrier().unwrap();
        });
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "writer_rebase_required",
            "{snapshot}"
        );
        assert_eq!(head(&store).unwrap(), baseline, "{snapshot}");
        position_known(&env, "a hold");
        write(&env, 11).unwrap();
        refused(write(&env, 12), CommitRefusal::UnarchivedBudgetExceeded);
        assert!(unknown_reasons(nonces[0]).is_empty(), "{snapshot}");

        let (env, store, h) = archived(budget, nonces[1]);
        let rival = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
        let claim = env.service.writer_fence.authority().unwrap().1.clone();
        env.meta.hook(Op::Put, AUTHORITY, move || {
            let current = rival.read().unwrap();
            let at = current.record.head.clone().unwrap();
            let moved = HeadRef {
                set_id: crate::server::cloud_backup::new_set_id(BASE + 7_000).unwrap(),
                manifest_sha256: "ab".repeat(32),
                index_sha256: None,
                sequence: at.sequence + 1,
                chain_sha256: "cd".repeat(32),
                ..at
            };
            rival.advance_head(&claim, &current, moved).unwrap();
        });
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "writer_rebase_required",
            "{snapshot}"
        );
        position_unknown(&env, &format!("a moved head, snapshot {snapshot}"));
        env.runtime.archive_now(&h).unwrap();
        assert!(head(&store).unwrap().index_sha256.is_none());
        position_known(&env, "recovered from a moved head");
        assert_eq!(unknown_reasons(nonces[1]), ["head_moved"], "{snapshot}");

        let (env, store, h) = archived(budget, nonces[2]);
        let c1 = sequence(&env);
        resembling_head_cas(&env);
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "writer_rebase_required",
            "{snapshot}"
        );
        let landed = head(&store).unwrap();
        assert_eq!(landed.sequence, c1, "{snapshot}");
        position_unknown(&env, &format!("a resembling head, snapshot {snapshot}"));
        env.runtime.archive_now(&h).unwrap();
        assert_ne!(head(&store).unwrap().set_id, landed.set_id);
        position_known(&env, "recovered from a resembling head");
        assert_eq!(unknown_reasons(nonces[2]), ["head_moved"], "{snapshot}");
    }
}

/// DD-009 S3 (e), design 3.3 and 4.2 row 306: a definite refusal before the
/// head CAS keeps the archived position. Every run's first object upload is
/// refused: the run fails, the head and the position stay where they were,
/// writes use only the budget left, and a later checkpoint releases
/// exactly its cut. For a checkpoint and for a snapshot. A regression guard
/// against marking every failed run.
#[test]
fn disposable_upload_refusal_keeps_the_position_and_the_remaining_budget() {
    for (snapshot, nonce) in [(false, 0x57), (true, 0x58)] {
        let (env, store, h) = archived(
            Budget {
                commits: 3,
                bytes: 1 << 20,
            },
            nonce,
        );
        let baseline = head(&store).unwrap();
        env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
        assert_eq!(
            code(archive(&env, &h, snapshot)),
            "cloud_store_failed",
            "{snapshot}"
        );
        assert_eq!(head(&store).unwrap(), baseline, "{snapshot}");
        position_known(&env, "a refused upload");
        write(&env, 11).unwrap();
        write(&env, 12).unwrap();
        refused(write(&env, 13), CommitRefusal::UnarchivedBudgetExceeded);
        env.runtime.archive_now(&h).unwrap();
        let next = head(&store).unwrap();
        assert_eq!(next.sequence, baseline.sequence + 3, "{snapshot}");
        assert!(next.index_sha256.is_some(), "{snapshot}");
        write(&env, 13).unwrap();
        assert!(unknown_reasons(nonce).is_empty(), "{snapshot}");
    }
}

/// DD-009 S3 (e), design 4.1 rows 5, 6, 10 and 11: before the first
/// baseline, no failed or unconfirmed first publication opens the latch,
/// even when the store holds a head that matches it. Each keeps its own
/// error, and the next run captures a new set and opens the latch.
/// Regression guards: the latch never opened on these before this slice.
#[test]
fn disposable_unconfirmed_first_publications_never_open_the_latch() {
    fn object_readback_differs(env: &Env) {
        let data = env.data.clone();
        env.data.hook(Op::Get, "/objects/", move || {
            let name = data
                .names()
                .into_iter()
                .find(|name| name.contains("/objects/"))
                .unwrap();
            let mut bytes = data.raw(&name).unwrap();
            bytes[0] ^= 0xff;
            data.set_raw(&name, &bytes);
        });
    }
    fn manifest_readback_differs(env: &Env) {
        let data = env.data.clone();
        env.data.hook(Op::Get, "/manifest.json", move || {
            let name = data
                .names()
                .into_iter()
                .find(|name| name.ends_with("/manifest.json"))
                .unwrap();
            let mut bytes = data.raw(&name).unwrap();
            bytes[0] ^= 0xff;
            data.set_raw(&name, &bytes);
        });
    }
    fn head_not_applied(env: &Env) {
        env.meta.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1);
    }
    type Inject = fn(&Env);
    let cases: [(&str, Inject, &str, u8); 5] = [
        (
            "an object readback differs (row 5)",
            object_readback_differs,
            "cloud_object_mismatch",
            0x59,
        ),
        (
            "the manifest readback differs (row 6)",
            manifest_readback_differs,
            "cloud_set_corrupt",
            0x5b,
        ),
        (
            "the head CAS is not applied (row 10)",
            head_not_applied,
            "writer_rebase_required",
            0x5d,
        ),
        (
            "the head CAS landed and cannot be read back (row 10)",
            unresolved_head_cas,
            "writer_authority_unresolved",
            0x5e,
        ),
        (
            "the head reads back under another revision (row 11)",
            resembling_head_cas,
            "writer_rebase_required",
            0x5f,
        ),
    ];
    for (what, inject, expected, nonce) in cases {
        let (env, store, h) = configured_as(
            Budget {
                commits: 5,
                bytes: 1 << 20,
            },
            nonce,
        );
        inject(&env);
        assert_eq!(code(env.runtime.run_now(&h)), expected, "{what}");
        assert_eq!(
            code(env.service.writer_fence.admit_mutation()),
            "writer_archive_not_ready",
            "{what}"
        );
        assert!(!env.service.writer_fence.ready(), "{what}");
        let landed = head(&store);
        env.runtime.run_now(&h).unwrap();
        let baseline = head(&store).unwrap();
        assert!(
            landed.is_none_or(|landed| landed.set_id != baseline.set_id),
            "{what}"
        );
        position_known(&env, what);
    }
}

// --------------- DD-009 S3 (f): only HA objects, and a successor's own set

/// Every object of both stores, by store and name.
fn objects(env: &Env) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut objects = std::collections::BTreeMap::new();
    for (store, memory) in [("meta", &env.meta), ("data", &env.data)] {
        for name in memory.names() {
            objects.insert(format!("{store} {name}"), memory.raw(&name).unwrap());
        }
    }
    objects
}

/// Waits for the next wall-clock second, so that the next set id sorts after
/// every earlier one (set ids carry seconds and a random suffix).
fn next_second() {
    let now = crate::current_time_ms();
    std::thread::sleep(std::time::Duration::from_millis(1_010 - now % 1_000));
}

/// DD-009 S3 (f), design 4.1 row 13: a successor's first baseline never
/// continues its predecessor's archive.
/// - Epoch E archives a baseline at C0 and a checkpoint at C0+1, then commits
///   one more record that it never archives. The transfer freezes E's head
///   as the base of epoch E+1.
/// - E+1 restores that exact base with the calls writer startup makes
///   (`restore_base`: pin, fetch, `restore_ha_head`, release): E's archived
///   records, lineage and sequence, without the unarchived record. It
///   claims and runs an archive cycle before it has any head.
/// - The cycle publishes a new set at the restored sequence, which is E's
///   head sequence, under E+1 and its own writer and with no archive index.
///   It changes none of E's objects, and only then does E+1 serve data.
#[test]
fn disposable_successor_baseline_never_continues_old_index() {
    let budget = Budget {
        commits: 5,
        bytes: 1 << 20,
    };
    let (env, store, h) = archived(budget, 0x64);
    let c0 = sequence(&env) - 1;
    let report = env.runtime.archive_now(&h).unwrap();
    assert_eq!(report["checkpoint"]["sequence"], c0 + 1);
    let frozen = head(&store).unwrap();
    assert!(frozen.index_sha256.is_some());
    write(&env, 99).unwrap();
    let observed = store.read().unwrap();
    store
        .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
        .unwrap();
    let recovering = store.read().unwrap();
    assert_eq!(recovering.record.base.as_ref(), Some(&frozen));
    assert!(recovering.record.head.is_none());

    let dir = tempfile::tempdir().unwrap();
    let sets = Sets::new(
        env.meta.clone(),
        env.data.clone(),
        false,
        "vlite/prod/".into(),
    );
    let now = crate::current_time_ms();
    let pin = sets
        .pin(
            &frozen.set_id,
            "successor base",
            cloud::PinKind::Operation,
            now,
        )
        .unwrap();
    let download = dir.path().join("download");
    cloud::create_private_subdir(&download).unwrap();
    let fetched = sets
        .fetch_with(&frozen.set_id, &pin.id, &download, 1 << 30)
        .unwrap();
    sets.restore_ha_head(&fetched, &download, &frozen).unwrap();
    sets.release(&frozen.set_id, &pin.id, now).unwrap();
    let detail = maintenance::inspect_detail(&fetched.database).unwrap();
    assert_eq!(
        (detail.inspection.commits, detail.lineage),
        (frozen.sequence, env.service.lineage)
    );
    {
        let restored = Database::open_read_only(&fetched.database).unwrap();
        let owner = env.service.database.read().unwrap();
        let original = owner.as_ref().unwrap();
        for id in [1, 2, 3, 4, 10] {
            assert_eq!(restored.get(id).unwrap(), original.get(id).unwrap(), "{id}");
        }
        assert!(original.get(99).unwrap().is_some());
        assert!(restored.get(99).unwrap().is_none());
    }

    let (claim, _) = store.claim(&recovering, BASE).unwrap();
    assert_eq!(claim.epoch, frozen.epoch + 1);
    let writer_id = claim.writer_id.clone();
    let identity = AttemptIdentity {
        installation_id: INSTALLATION_ID.into(),
        scope_id: "runtime".into(),
        lineage: lineage_hex(env.service.lineage).unwrap(),
        target: serde_json::from_value(target()).unwrap(),
        epoch: claim.epoch,
        writer_id: claim.writer_id.clone(),
        attempt: AttemptNonce::new([0x65; 16]),
    };
    let fence = WriterFence::disposable(
        AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
        claim,
        identity.clone(),
        claim_linkage(),
        budget,
    )
    .unwrap();
    fence.transition(FenceState::Recovering).unwrap();
    fence.transition(FenceState::Serving).unwrap();
    let mut successor = Service::new(Database::open(&fetched.database).unwrap());
    successor
        .ops
        .configure(
            None,
            Some(fetched.database.clone()),
            None,
            &ops::Schedule::default(),
        )
        .unwrap();
    Arc::get_mut(&mut successor.serve).unwrap().mode = crate::server::ServeMode::Writer;
    fence
        .install_meter(successor.database.write().unwrap().as_mut().unwrap())
        .unwrap();
    successor.writer_fence = fence;
    let connector: Connector = {
        let (meta, data) = (env.meta.clone(), env.data.clone());
        Box::new(move |target: &Target| {
            Ok(Sets::new(
                meta.clone(),
                data.clone(),
                false,
                target.prefix.clone(),
            ))
        })
    };
    let runtime = Runtime::open_attempt_with(dir.path().join("backup-state"), &identity, connector)
        .unwrap()
        .with_attempt_work(fake_port(&identity));
    runtime.seed_installation(INSTALLATION_ID).unwrap();
    let h2 = Handle::new(&successor);
    runtime
        .configure(disposable_policy(budget.commits, budget.bytes), &h2, BASE)
        .unwrap();
    assert_eq!(
        code(successor.writer_fence.admit_mutation()),
        "writer_archive_not_ready"
    );

    let before = objects(&env);
    let report = runtime.archive_now(&h2).unwrap();
    let new = head(&store).unwrap();
    assert_ne!(new.set_id, frozen.set_id);
    assert_eq!(report["set_id"], new.set_id.as_str());
    assert_eq!(
        (new.epoch, new.sequence, new.index_sha256.as_deref()),
        (frozen.epoch + 1, frozen.sequence, None)
    );
    let manifest = env
        .data
        .raw(&format!("vlite/prod/sets/{}/manifest.json", new.set_id))
        .unwrap();
    let manifest = cloud::parse_ha_manifest(&manifest).unwrap();
    assert_eq!(
        (manifest.authority.epoch, manifest.authority.writer_id),
        (frozen.epoch + 1, writer_id)
    );
    assert_eq!(manifest.manifest.database.commits, frozen.sequence);
    let after = objects(&env);
    for (name, bytes) in &before {
        if name != "meta vlite/prod/authority.json" {
            assert_eq!(after.get(name), Some(bytes), "{name} changed");
        }
    }
    let first_head = format!("meta vlite/prod/writer-attempts/v1/e-{:020}/", new.epoch);
    for name in after.keys().filter(|name| !before.contains_key(*name)) {
        assert!(
            name.contains(&format!("/sets/{}/", new.set_id)) || name.starts_with(&first_head),
            "{name}"
        );
    }
    assert!(successor.writer_fence.ready());
    let mut owner = successor.database.write().unwrap();
    owner
        .as_mut()
        .unwrap()
        .put(11, &[11.0, 0.25, 1.0], b"s3")
        .unwrap();
}

/// DD-009 S3 (f), design 4.1 row 14: a disposable writer publishes only HA
/// objects, and only the head its authority selects counts.
/// - Its first baseline, a later snapshot whose head CAS is not applied, and
///   a checkpoint publish HA manifests naming this epoch, scope and writer,
///   and an HA index. No legacy manifest and no legacy `archive.json` is ever
///   written.
/// - The failed snapshot leaves a newer Published set that the authority never
///   selected, listed first and recorded as the runtime's last set. The
///   checkpoint still extends the authority's head set and adds nothing to
///   the orphan.
#[test]
fn disposable_publishes_only_ha_objects() {
    let budget = Budget {
        commits: 5,
        bytes: 1 << 20,
    };
    let (env, store, h) = archived(budget, 0x66);
    let first = head(&store).unwrap();
    let writer_id = store.read().unwrap().record.writer_id.unwrap();
    next_second();
    env.meta.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1);
    assert_eq!(code(env.runtime.run_now(&h)), "writer_rebase_required");
    assert_eq!(head(&store).unwrap(), first);
    let listing = env.runtime.list().unwrap();
    let orphan = listing["sets"][0]["set_id"].as_str().unwrap().to_owned();
    assert_ne!(orphan, first.set_id);
    assert_eq!(listing["sets"][0]["record"]["state"], "published");
    assert_eq!(listing["sets"][1]["set_id"], first.set_id.as_str());
    env.runtime
        .update(|loaded| loaded.status.last_set = Some(orphan.clone()))
        .unwrap();
    let orphaned = |objects: &std::collections::BTreeMap<String, Vec<u8>>| {
        objects
            .keys()
            .filter(|name| name.contains(&format!("/sets/{orphan}/")))
            .count()
    };
    let before = orphaned(&objects(&env));
    write(&env, 11).unwrap();
    let report = env.runtime.archive_now(&h).unwrap();
    assert_eq!(report["set_id"], first.set_id.as_str());
    let extended = head(&store).unwrap();
    assert_eq!(
        (extended.set_id.as_str(), extended.sequence),
        (first.set_id.as_str(), first.sequence + 2)
    );
    assert_eq!(orphaned(&objects(&env)), before);
    let mut manifests = Vec::new();
    for name in env.data.names() {
        assert!(!name.ends_with("/archive.json"), "{name}");
        if name.ends_with("/manifest.json") {
            let bytes = env.data.raw(&name).unwrap();
            assert!(
                serde_json::from_slice::<Manifest>(&bytes).is_err(),
                "{name}"
            );
            let manifest = cloud::parse_ha_manifest(&bytes).unwrap();
            assert_eq!(
                (
                    manifest.schema.as_str(),
                    manifest.authority.epoch,
                    manifest.authority.writer_id.as_str(),
                    manifest.authority.scope_id.as_str(),
                ),
                (
                    "vlite.cloud-backup-ha-manifest/1",
                    first.epoch,
                    writer_id.as_str(),
                    "runtime"
                ),
                "{name}"
            );
            manifests.push(manifest.manifest.set_id);
        }
    }
    manifests.sort();
    let mut expected = vec![first.set_id.clone(), orphan];
    expected.sort();
    assert_eq!(manifests, expected);
    let index = env
        .data
        .raw(&format!(
            "vlite/prod/sets/{}/objects/{}",
            first.set_id,
            extended.index_sha256.unwrap()
        ))
        .unwrap();
    assert_eq!(
        cloud::archive::parse_ha_index(&index).unwrap().set_id,
        first.set_id
    );
    let index: Value = serde_json::from_slice(&index).unwrap();
    assert_ne!(index["schema"], cloud::archive::ARCHIVE_SCHEMA);
}
