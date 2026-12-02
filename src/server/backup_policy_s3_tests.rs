//! DD-009 S3 runtime tests for the opt-in disposable writer: the archive
//! policy budget, the first baseline, cut receipts and quarantine-only
//! collection. Legacy behaviour is covered by the existing tests in
//! `backup_policy.rs`, which this file does not change.
use super::tests::{BASE, Env, archiving, code, setup};
use super::*;
use crate::server::authority::AuthorityStore;
use crate::server::writer_fence::admission::{
    Budget,
    tests::{budget, target},
};
use crate::server::writer_fence::attempt::{AttemptIdentity, AttemptNonce};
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

const INSTALLATION_ID: &str = "0123456789abcdef";

/// A file-backed runtime whose service is a serving DD-009 disposable
/// writer with `budget`, claimed on the runtime's target. The archive
/// policy is not configured yet.
pub(super) fn setup_disposable(budget: Budget) -> (Env, AuthorityStore) {
    let mut env = setup();
    env.runtime.seed_installation(INSTALLATION_ID).unwrap();
    let store = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
    let lineage = lineage_hex(env.service.lineage).unwrap();
    let prepared = store.create(INSTALLATION_ID, "runtime", &lineage).unwrap();
    let (claim, _) = store.claim(&prepared, BASE).unwrap();
    let identity = AttemptIdentity {
        installation_id: INSTALLATION_ID.into(),
        scope_id: "runtime".into(),
        lineage,
        target: serde_json::from_value(target()).unwrap(),
        epoch: claim.epoch,
        writer_id: claim.writer_id.clone(),
        attempt: AttemptNonce::new([5; 16]),
    };
    let fence = WriterFence::disposable(
        AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
        claim,
        identity,
        budget,
    )
    .unwrap();
    fence.transition(FenceState::Recovering).unwrap();
    fence.transition(FenceState::Serving).unwrap();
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
