#![cfg(feature = "server")]
//! Wave2 operational surfaces: scoped credentials (F9), persistent audit,
//! scheduled backups with manifests/verify/drill/retention (F7), automatic
//! maintenance (F6) and Prometheus/slow-query diagnostics (F8).

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tower::ServiceExt;
use vlite::{
    CreateOptions, Database, EncryptionKey, FormatVersion,
    changes::FeedCursor,
    maintenance,
    server::{BearerToken, ServerOptions, Service, configured_admin_router},
};

const ADMIN: &str = "admin_secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const READER: &str = "reader_secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";

#[tokio::test]
async fn kv_engine_errors_have_explicit_rest_status_and_code() {
    let dir = tempfile::tempdir().unwrap();
    let db =
        Database::create_with_format(dir.path().join("wide.vlite"), 2, FormatVersion::V5).unwrap();
    let (_, app) = start(db, options(&dir.path().join("wide-admin")));
    let (status, body) = call(
        &app,
        Some(ADMIN),
        "GET",
        "/v1/collections/default/kv/entry?namespace=n&key=k",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "not_kv_collection");
    let (status, body) = call(
        &app,
        Some(ADMIN),
        "GET",
        "/v1/collections/default/kv/entry?namespace=&key=k",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "invalid_input");
    let mut db =
        Database::create_with_format(dir.path().join("kv.vlite"), 1, FormatVersion::V5).unwrap();
    let slot = vlite::kv::first_slot("n", "k");
    for offset in 0..16 {
        db.put(slot.wrapping_add(offset), &[0.0], b"occupied")
            .unwrap();
    }
    let (_, app) = start(db, options(&dir.path().join("kv-admin")));
    let (status, body) = call(
        &app,
        Some(ADMIN),
        "PUT",
        "/v1/collections/default/kv/entry",
        Some(json!({"namespace":"n","key":"k","value_base64":""})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "kv_slots_exhausted");
}

async fn raw(
    app: &Router,
    token: Option<&str>,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, String, String) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = match body {
        Some(value) => {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_owned())
        .unwrap_or_default();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).unwrap(),
    )
}

async fn call(
    app: &Router,
    token: Option<&str>,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, text) = raw(app, token, method, uri, body).await;
    let value = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    };
    (status, value)
}

async fn admin(app: &Router, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, value) = call(app, Some(ADMIN), method, uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {value}");
    value
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

fn options(directory: &Path) -> ServerOptions {
    ServerOptions {
        admin_token: Some(BearerToken::new(ADMIN).unwrap()),
        read_only_token: Some(BearerToken::new(READER).unwrap()),
        admin_directory: Some(directory.to_owned()),
        ..ServerOptions::default()
    }
}

fn start(db: Database, options: ServerOptions) -> (Service, Router) {
    let service = Service::new(db);
    let app = configured_admin_router(service.clone(), options).unwrap();
    (service, app)
}

fn v4(path: &Path) -> Database {
    Database::create_with_format(path, 2, FormatVersion::V4).unwrap()
}

async fn credential(
    app: &Router,
    collections: &[&str],
    operations: &[&str],
    expires: u64,
) -> (String, String) {
    let (status, created) = call(
        app,
        Some(ADMIN),
        "POST",
        "/v1/admin/credentials",
        Some(
            json!({"name":"svc","collections":collections,"operations":operations,
            "expires_unix_ms":expires}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    (
        created["credential"]["id"].as_str().unwrap().to_owned(),
        created["token"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn scoped_credentials_enforce_collection_and_operation_scope_without_leaks() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let (service, app) = start(v4(&dir.path().join("db.vlite")), options(&admin_dir));
    for name in ["docs", "secret"] {
        admin(
            &app,
            "POST",
            "/v1/collections",
            Some(json!({"name":name,"dimensions":2})),
        )
        .await;
        admin(
            &app,
            "PUT",
            &format!("/v1/collections/{name}/vectors/1"),
            Some(json!({"vector":[1,0]})),
        )
        .await;
    }
    let (id, token) = credential(&app, &["docs"], &["read", "search"], now_ms() + 600_000).await;
    assert!(token.starts_with(&format!("vlk_{id}_")));
    let token = token.as_str();

    // Capabilities report the scope (and never the secret).
    let (status, caps) = call(&app, Some(token), "GET", "/v1/capabilities", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(caps["role"], "scoped");
    assert_eq!(caps["scope"]["collections"], json!(["docs"]));
    assert!(!caps.to_string().contains(&token[17..]));

    // Allowed: read and search in the bound collection.
    let (status, _) = call(
        &app,
        Some(token),
        "GET",
        "/v1/collections/docs/vectors/1",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, hits) = call(
        &app,
        Some(token),
        "POST",
        "/v1/collections/docs/search",
        Some(json!({"vector":[1,0],"k":1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{hits}");

    // Denied: other collection, legacy default, writes, admin routes,
    // lazy-build search, and existence probing of unknown names.
    for (method, uri, body) in [
        ("GET", "/v1/collections/secret/vectors/1", None),
        ("GET", "/v1/collections/missing/vectors/1", None),
        ("GET", "/v1/vectors/1", None),
        ("GET", "/v1/database", None),
        (
            "PUT",
            "/v1/collections/docs/vectors/2",
            Some(json!({"vector":[0,1]})),
        ),
        (
            "POST",
            "/v1/collections",
            Some(json!({"name":"x","dimensions":2})),
        ),
        ("GET", "/v1/admin/credentials", None),
        ("GET", "/v1/admin/audit/persistent", None),
        ("POST", "/v1/admin/backups", None),
        ("GET", "/v1/index/hnsw/rebuild", None),
        (
            "POST",
            "/v1/collections/docs/search",
            Some(json!({"vector":[1,0],"k":1,"mode":"approximate"})),
        ),
    ] {
        let (status, error) = call(&app, Some(token), method, uri, body).await;
        assert!(
            status == StatusCode::FORBIDDEN,
            "{method} {uri}: {status} {error}"
        );
    }

    // Collection list is filtered to the grant.
    let (status, list) = call(&app, Some(token), "GET", "/v1/collections", None).await;
    assert_eq!(status, StatusCode::OK);
    let names = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["docs"]);

    // Metrics need the diagnostics operation; without it they are denied.
    let (status, _) = call(&app, Some(token), "GET", "/metrics", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, diag) = credential(&app, &["docs"], &["diagnostics"], now_ms() + 600_000).await;
    let (status, metrics) = call(&app, Some(&diag), "GET", "/metrics", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(metrics["scoped"], true);
    assert!(
        metrics.get("requests_total").is_none(),
        "no global counters"
    );
    for key in [
        "group_commit_enabled",
        "snapshot_reads_enabled",
        "read_snapshot_active_captures",
        "read_snapshot_retained_logical_bytes",
    ] {
        assert!(metrics.get(key).is_none(), "scoped metrics leaked {key}");
    }
    assert!(
        metrics
            .as_object()
            .unwrap()
            .keys()
            .all(|key| !key.starts_with("group_commit_")),
        "scoped metrics leaked group-commit counters"
    );
    let names = metrics["collections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["docs"]);

    // Denials are counted and audited (rate limited) without secrets.
    let metrics = admin(&app, "GET", "/metrics", None).await;
    assert!(metrics["credential_denials_total"].as_u64().unwrap() >= 10);
    let audit = admin(&app, "GET", "/v1/admin/audit/persistent?limit=1000", None).await;
    assert_eq!(audit["enabled"], true);
    let text = audit.to_string();
    assert!(text.contains("credential_created"));
    assert!(text.contains("credential_denied"));
    assert!(!text.contains(&token[17..]), "secret never audited");

    // Secrets are stored only as hashes.
    let stored = std::fs::read_to_string(admin_dir.join("credentials.json")).unwrap();
    assert!(stored.contains(&id));
    assert!(!stored.contains(&token[17..]));
    assert!(!stored.contains(&diag[17..]));
    service.close().await.unwrap();
}

#[tokio::test]
async fn credentials_expire_revoke_rotate_and_persist_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let path = dir.path().join("db.vlite");
    let (service, app) = start(v4(&path), options(&admin_dir));

    // Mandatory, bounded expiry.
    for expires in [0, now_ms() - 1, now_ms() + 400 * 86_400_000] {
        let (status, error) = call(
            &app,
            Some(ADMIN),
            "POST",
            "/v1/admin/credentials",
            Some(json!({"name":"x","collections":["*"],"operations":["read"],
                "expires_unix_ms":expires})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    }
    let (status, _) = call(
        &app,
        Some(ADMIN),
        "POST",
        "/v1/admin/credentials",
        Some(json!({"name":"x","collections":["*"],"operations":["read"]})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // Read-only principals cannot manage credentials.
    let (status, _) = call(&app, Some(READER), "GET", "/v1/admin/credentials", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (keep_id, keep) = credential(&app, &["default"], &["read"], now_ms() + 600_000).await;
    let (revoke_id, revoked) = credential(&app, &["*"], &["read"], now_ms() + 600_000).await;
    // Created last with a margin: credential hashing is slow on unoptimized CI builds.
    let short_expiry = now_ms() + 30_000;
    let (_, short) = credential(&app, &["*"], &["read"], short_expiry).await;
    assert_eq!(
        call(&app, Some(&short), "GET", "/v1/database", None)
            .await
            .0,
        StatusCode::OK
    );
    let remaining = short_expiry.saturating_sub(now_ms());
    tokio::time::sleep(Duration::from_millis(remaining + 200)).await;
    let (status, error) = call(&app, Some(&short), "GET", "/v1/database", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["error"]["code"], "credential_expired");

    admin(
        &app,
        "POST",
        &format!("/v1/admin/credentials/{revoke_id}/revoke"),
        None,
    )
    .await;
    assert_eq!(
        call(&app, Some(&revoked), "GET", "/v1/database", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    // Wrong secret for a real ID and garbage tokens are plain 401.
    let forged = format!("{}{}", &keep[..17], "A".repeat(43));
    for bad in [forged.as_str(), "vlk_short", "vlk_aaaaaaaaaaaa_bad"] {
        assert_eq!(
            call(&app, Some(bad), "GET", "/v1/database", None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }

    // Rotation: new token works; old one only for the grace period.
    let rotated = admin(
        &app,
        "POST",
        &format!("/v1/admin/credentials/{keep_id}/rotate"),
        Some(json!({"grace_seconds":0})),
    )
    .await;
    let fresh = rotated["token"].as_str().unwrap().to_owned();
    assert_eq!(rotated["credential"]["rotated_from"], keep_id.as_str());
    assert_eq!(
        call(&app, Some(&fresh), "GET", "/v1/database", None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, Some(&keep), "GET", "/v1/database", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "POST",
        &format!("/v1/admin/credentials/{revoke_id}/rotate"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "credential_inactive");
    service.close().await.unwrap();

    // Restart with the same database and admin directory.
    let (service, app) = start(Database::open(&path).unwrap(), options(&admin_dir));
    assert_eq!(
        call(&app, Some(&fresh), "GET", "/v1/database", None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&app, Some(&revoked), "GET", "/v1/database", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let list = admin(&app, "GET", "/v1/admin/credentials", None).await;
    let states = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["state"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert!(states.contains(&"revoked") && states.contains(&"expired"));
    assert!(!list.to_string().contains("secret_sha256"));
    let audit = admin(&app, "GET", "/v1/admin/audit/persistent", None).await;
    let events = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["event"].as_str())
        .collect::<Vec<_>>();
    for event in [
        "credential_created",
        "credential_revoked",
        "credential_rotated",
    ] {
        assert!(events.contains(&event), "{events:?}");
    }
    service.close().await.unwrap();
}

#[tokio::test]
async fn scopes_fail_closed_on_recreated_collections_and_switched_databases() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let (service, app) = start(v4(&dir.path().join("a.vlite")), options(&admin_dir));
    admin(
        &app,
        "POST",
        "/v1/collections",
        Some(json!({"name":"docs","dimensions":2})),
    )
    .await;
    let (_, token) = credential(&app, &["docs"], &["read", "write"], now_ms() + 600_000).await;
    let (_, everything) = credential(&app, &["*"], &["read"], now_ms() + 600_000).await;
    assert_eq!(
        call(&app, Some(&token), "GET", "/v1/collections/docs", None)
            .await
            .0,
        StatusCode::OK
    );
    // Drop and recreate with the same name: new collection ID, no access.
    admin(&app, "DELETE", "/v1/collections/docs", None).await;
    admin(
        &app,
        "POST",
        "/v1/collections",
        Some(json!({"name":"docs","dimensions":2})),
    )
    .await;
    for (method, uri, body) in [
        ("GET", "/v1/collections/docs", None),
        (
            "PUT",
            "/v1/collections/docs/vectors/1",
            Some(json!({"vector":[1,1]})),
        ),
    ] {
        let (status, error) = call(&app, Some(&token), method, uri, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
        assert_eq!(error["error"]["code"], "forbidden_scope");
    }
    let (_, list) = call(&app, Some(&token), "GET", "/v1/collections", None).await;
    assert_eq!(list["items"], json!([]));
    service.close().await.unwrap();

    // Same admin directory, different database lineage: every scoped token
    // (including `*`) fails closed.
    let (service, app) = start(v4(&dir.path().join("b.vlite")), options(&admin_dir));
    for token in [&token, &everything] {
        let (status, error) = call(&app, Some(token), "GET", "/v1/database", None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
        let (status, _) = call(&app, Some(token), "GET", "/v1/collections", None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    service.close().await.unwrap();
}

#[tokio::test]
async fn change_feed_routes_report_requires_format_v4_on_old_files() {
    let dir = tempfile::tempdir().unwrap();
    let (service, app) = start(
        Database::create_with_format(dir.path().join("v3.vlite"), 2, FormatVersion::V3).unwrap(),
        options(&dir.path().join("admin3")),
    );
    let caps = admin(&app, "GET", "/v1/capabilities", None).await;
    assert_eq!(caps["features"]["change_feed"], false);
    for uri in ["/v1/changes", "/v1/admin/replication/export?max_bytes=4096"] {
        let (status, error) = call(&app, Some(ADMIN), "GET", uri, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {error}");
        assert_eq!(error["error"]["code"], "requires_format_v4", "{uri}");
    }
    service.close().await.unwrap();
    // A format-v4 file serves both routes.
    let (service, app) = start(
        v4(&dir.path().join("v4.vlite")),
        options(&dir.path().join("admin4")),
    );
    let caps = admin(&app, "GET", "/v1/capabilities", None).await;
    assert_eq!(caps["features"]["change_feed"], true);
    admin(&app, "GET", "/v1/changes", None).await;
    admin(
        &app,
        "GET",
        "/v1/admin/replication/export?max_bytes=4096",
        None,
    )
    .await;
    service.close().await.unwrap();
}

#[tokio::test]
async fn change_feed_cursor_failures_are_client_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("feed.vlite");
    let mut db = v4(&path);
    for id in 1..=5u64 {
        db.put(id, &[1.0, id as f32], b"").unwrap();
    }
    let (service, app) = start(db, options(&dir.path().join("admin")));
    let page = admin(&app, "GET", "/v1/changes", None).await;
    let cursor = page["next_cursor"].as_str().unwrap().to_owned();
    let head: u64 = page["head"].as_str().unwrap().parse().unwrap();

    let (status, error) = call(&app, Some(ADMIN), "GET", "/v1/changes?cursor=garbage", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["error"]["code"], "invalid_cursor");

    let mut ahead = FeedCursor::from_token(&cursor).unwrap();
    ahead.sequence += 1000;
    for uri in [
        format!("/v1/changes?cursor={}", ahead.to_token()),
        format!(
            "/v1/admin/replication/export?after_sequence={}&max_bytes=4096",
            head + 1000
        ),
    ] {
        let (status, error) = call(&app, Some(ADMIN), "GET", &uri, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {error}");
        assert_eq!(error["error"]["code"], "cursor_ahead", "{uri}");
    }
    service.close().await.unwrap();

    // Compaction starts a new lineage, so the old cursor can no longer be honoured.
    let compacted = dir.path().join("compacted.vlite");
    maintenance::compact(&path, &compacted).unwrap();
    let (service, app) = start(
        Database::open(&compacted).unwrap(),
        options(&dir.path().join("admin-compacted")),
    );
    let uri = format!("/v1/changes?cursor={cursor}");
    let (status, error) = call(&app, Some(ADMIN), "GET", &uri, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "cursor_compacted");
    service.close().await.unwrap();
}

#[tokio::test]
async fn feed_cursors_before_a_directory_checkpoint_are_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let mut db = Database::create_directory(&store, 2, vlite::CreateOptions::default()).unwrap();
    db.set_checkpoint_threshold(None);
    for id in 1..=4u64 {
        db.put(id, &[1.0, id as f32], b"").unwrap();
    }
    let lineage = db.lineage().unwrap();
    assert_eq!(db.checkpoint().unwrap(), Some(4));
    db.put(9, &[9.0, 9.0], b"").unwrap();
    let (service, app) = start(db, options(&dir.path().join("admin")));
    let early = FeedCursor {
        lineage,
        sequence: 2,
    };
    for uri in [
        format!("/v1/changes?cursor={}", early.to_token()),
        "/v1/admin/replication/export?after_sequence=2&max_bytes=4096".to_owned(),
    ] {
        let (status, error) = call(&app, Some(ADMIN), "GET", &uri, None).await;
        assert_eq!(status, StatusCode::CONFLICT, "{uri}: {error}");
        assert_eq!(error["error"]["code"], "cursor_before_history", "{uri}");
    }
    let floor = FeedCursor {
        lineage,
        sequence: 4,
    };
    let uri = format!("/v1/changes?cursor={}", floor.to_token());
    let (status, page) = call(&app, Some(ADMIN), "GET", &uri, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["head"], "5");
    service.close().await.unwrap();
}

#[tokio::test]
async fn restore_targets_the_log_cannot_serve_are_client_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = v4(&dir.path().join("db.vlite"));
    db.put(1, &[1.0, 0.0], b"").unwrap();
    db.put(2, &[0.0, 1.0], b"").unwrap();
    let (service, app) = start(db, options(&dir.path().join("admin")));
    let backup = admin(&app, "POST", "/v1/admin/backups", None).await["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let restore = |target: Value| {
        let mut body = json!({"backup": backup});
        body.as_object_mut()
            .unwrap()
            .extend(target.as_object().unwrap().clone());
        call(&app, Some(ADMIN), "POST", "/v1/admin/restores", Some(body))
    };
    let (status, error) = restore(json!({"sequence": 9999})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["error"]["code"], "invalid_restore_target");
    // This file was created without commit timestamps.
    let (status, error) = restore(json!({"timestamp_ms": 5})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "timestamps_unavailable");
    // A revision inside the log still restores.
    let (status, restored) = restore(json!({"sequence": 1})).await;
    assert_eq!(status, StatusCode::CREATED, "{restored}");
    assert_eq!(restored["inspection"]["live_records"], 1);
    service.close().await.unwrap();
}

#[tokio::test]
async fn disk_index_failures_are_client_errors() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = v4(&dir.path().join("db.vlite"));
    for id in 1..=3u64 {
        db.put(id, &[1.0, id as f32], b"").unwrap();
    }
    let (service, app) = start(db, options(&dir.path().join("admin")));
    let search = json!({"vector": [1.0, 1.0], "k": 1, "ef_search": 16});
    let probe = "/v1/collections/default/search/disk-ann";
    let (status, error) = call(&app, Some(ADMIN), "POST", probe, Some(search.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "disk_ann_not_built");
    admin(
        &app,
        "POST",
        "/v1/collections/default/index/disk-ann",
        Some(json!({})),
    )
    .await;
    let fresh = admin(&app, "POST", probe, Some(search.clone())).await;
    assert_eq!(fresh["hits"].as_array().unwrap().len(), 1, "{fresh}");
    // Any commit after the build leaves the sidecar describing an older state.
    admin(
        &app,
        "PUT",
        "/v1/collections/default/vectors/9",
        Some(json!({"vector": [1.0, 9.0]})),
    )
    .await;
    let (status, error) = call(&app, Some(ADMIN), "POST", probe, Some(search)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "stale_index");
    service.close().await.unwrap();

    // Encrypted databases never get plaintext sidecars.
    let encrypted = Database::create_with_options(
        dir.path().join("encrypted.vlite"),
        2,
        CreateOptions {
            encryption: Some(EncryptionKey::from_bytes([1; 32])),
            ..CreateOptions::default()
        },
    )
    .unwrap();
    let (service, app) = start(encrypted, options(&dir.path().join("admin-encrypted")));
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "POST",
        "/v1/collections/default/index/disk-ann",
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "sidecar_unavailable");
    service.close().await.unwrap();
}

#[tokio::test]
async fn credentials_require_admin_token_directory_and_v4() {
    let dir = tempfile::tempdir().unwrap();
    // No admin directory.
    let (service, app) = start(
        v4(&dir.path().join("a.vlite")),
        ServerOptions {
            admin_token: Some(BearerToken::new(ADMIN).unwrap()),
            ..ServerOptions::default()
        },
    );
    let (status, error) = call(&app, Some(ADMIN), "GET", "/v1/admin/credentials", None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "credentials_disabled");
    let caps = admin(&app, "GET", "/v1/capabilities", None).await;
    assert_eq!(caps["features"]["scoped_credentials"], false);
    service.close().await.unwrap();
    // v3 database: creation fails explicitly.
    let (service, app) = start(
        Database::create_with_format(dir.path().join("v3.vlite"), 2, FormatVersion::V3).unwrap(),
        options(&dir.path().join("admin3")),
    );
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "POST",
        "/v1/admin/credentials",
        Some(json!({"name":"x","collections":["*"],"operations":["read"],
            "expires_unix_ms":now_ms() + 60_000})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["error"]["code"], "requires_format_v4");
    service.close().await.unwrap();
    // A corrupt credential store fails startup rather than dropping grants.
    let bad = dir.path().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("credentials.json"), b"{not json").unwrap();
    let service = Service::new(v4(&dir.path().join("c.vlite")));
    assert!(configured_admin_router(service.clone(), options(&bad)).is_err());
    service.close().await.unwrap();
}

#[tokio::test]
async fn backups_have_manifests_verify_drill_and_bounded_retention() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let mut db = v4(&dir.path().join("db.vlite"));
    db.put(1, &[1.0, 2.0], b"").unwrap();
    let (service, app) = start(db, options(&admin_dir));

    // Off by default; validated; read-only cannot change it.
    let schedule = admin(&app, "GET", "/v1/admin/backups/schedule", None).await;
    assert_eq!(schedule["config"]["enabled"], false);
    assert_eq!(schedule["config"]["retention_enabled"], false);
    for body in [
        json!({"interval_secs":1}),
        json!({"retain_last":0}),
        json!({"unknown":1}),
    ] {
        let (status, _) = call(
            &app,
            Some(ADMIN),
            "PUT",
            "/v1/admin/backups/schedule",
            Some(body),
        )
        .await;
        assert!(status.is_client_error());
    }
    let (status, _) = call(
        &app,
        Some(READER),
        "PUT",
        "/v1/admin/backups/schedule",
        Some(json!({"enabled":true})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Manual backup writes a verified manifest.
    let manual = admin(&app, "POST", "/v1/admin/backups", None).await;
    let first = manual["name"].as_str().unwrap().to_owned();
    assert_eq!(manual["manifest"]["live_records"], 1);
    assert_eq!(manual["manifest"]["format_version"], 4);
    assert!(manual["manifest"]["lineage"].is_string());
    assert!(admin_dir.join(format!("{first}.manifest.json")).exists());

    // Scheduled run: backup + verify + drill.
    admin(
        &app,
        "PUT",
        "/v1/admin/backups/schedule",
        Some(json!({"retention_enabled":true,"retain_last":1,"drill_every":1})),
    )
    .await;
    let run = admin(&app, "POST", "/v1/admin/backups/schedule/run", None).await;
    assert_eq!(run["manifest"]["drill"]["status"], "passed", "{run}");
    let second = run["name"].as_str().unwrap().to_owned();
    // retain_last 1 keeps the newest; the older manual backup is deleted.
    assert_eq!(run["retention_deleted"], json!([first]));
    assert!(!admin_dir.join(&first).exists());
    assert!(admin_dir.join(&second).exists());

    // Explicit verify and drill.
    let verified = admin(
        &app,
        "POST",
        &format!("/v1/admin/backups/{second}/verify"),
        None,
    )
    .await;
    assert_eq!(verified["verified"], true);
    let drilled = admin(
        &app,
        "POST",
        &format!("/v1/admin/backups/{second}/drill"),
        None,
    )
    .await;
    assert_eq!(drilled["drill"]["status"], "passed");
    assert!(drilled["probes"].as_u64().unwrap() >= 1);

    // Corruption is detected, counted and reported, never hidden.
    let mut bytes = std::fs::read(admin_dir.join(&second)).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(admin_dir.join(&second), &bytes).unwrap();
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "POST",
        &format!("/v1/admin/backups/{second}/verify"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "verification_failed");
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "POST",
        &format!("/v1/admin/backups/{second}/drill"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "drill_failed");
    // Path traversal and unknown names are rejected.
    let (status, _) = call(
        &app,
        Some(ADMIN),
        "POST",
        "/v1/admin/backups/..%2Fdb.vlite/verify",
        None,
    )
    .await;
    assert!(status.is_client_error());

    let metrics = admin(&app, "GET", "/metrics", None).await;
    assert_eq!(metrics["backup_runs_total"], 1);
    assert_eq!(metrics["backup_verify_failures_total"], 1);
    assert_eq!(metrics["backup_drill_failures_total"], 1);
    assert_eq!(metrics["backup_retention_deleted_total"], 1);
    let audit = admin(&app, "GET", "/v1/admin/audit/persistent?limit=1000", None).await;
    let text = audit.to_string();
    for event in [
        "backup_created",
        "backup_scheduled",
        "backup_retention_delete",
        "backup_verify_failed",
        "backup_drill",
    ] {
        assert!(text.contains(event), "{event}");
    }
    let list = admin(&app, "GET", "/v1/admin/backups", None).await;
    assert!(list["items"][0]["manifest"].is_object());
    service.close().await.unwrap();
}

async fn preview(app: &Router, name: &str) -> Value {
    let uri = format!("/v1/admin/backups/{name}/compaction-preview");
    let (status, job) = call(app, Some(ADMIN), "POST", &uri, Some(json!({}))).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{job}");
    assert_eq!(job["name"], name);
    assert_eq!(job["status"], "running");
    assert!(job["id"].is_string());
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let result = admin(app, "GET", &uri, None).await;
            assert_eq!(result["id"], job["id"]);
            if result["status"] != "running" {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("preview did not finish")
}

#[tokio::test]
async fn compaction_preview_measures_only_the_backup_and_keeps_live_access() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let path = dir.path().join("live.vlite");
    let mut db = Database::create(&path, 2).unwrap();
    db.create_graph("notes").unwrap();
    db.graph_mut("notes")
        .unwrap()
        .create_node("one", &[], &Default::default())
        .unwrap();
    for i in 0..32 {
        db.put(1, &[1., 2.], &[i; 4096]).unwrap();
    }
    let (service, app) = start(db, options(&admin_dir));
    let caps = admin(&app, "GET", "/v1/capabilities", None).await;
    assert_eq!(caps["features"]["backup_compaction_preview"], true);
    assert_eq!(caps["features"]["compaction"], false);
    let backup = admin(&app, "POST", "/v1/admin/backups", None).await;
    let name = backup["name"].as_str().unwrap();
    let source = admin_dir.join(name);
    let manifest = admin_dir.join(format!("{name}.manifest.json"));
    let original = std::fs::read(&source).unwrap();
    let sidecar = std::fs::read(&manifest).unwrap();

    // A newer collection and its grant must not be counted as part of this backup.
    admin(
        &app,
        "POST",
        "/v1/collections",
        Some(json!({"name":"later","dimensions":2})),
    )
    .await;
    let (id, token) = credential(&app, &["later"], &["read"], now_ms() + 600_000).await;
    credential(&app, &["*"], &["backup"], now_ms() + 600_000).await;
    let keys = std::fs::read(admin_dir.join("credentials.json")).unwrap();
    let schedule = admin(&app, "GET", "/v1/admin/backups/schedule", None).await;
    let live_len = std::fs::metadata(&path).unwrap().len();
    let result = preview(&app, name).await;
    assert_eq!(result["status"], "succeeded", "{result}");
    assert!(!result.to_string().contains(&id));
    assert!(!result.to_string().contains(&token));
    let report = &result["report"];
    let stage = dir.path().join("stage");
    maintenance::convert_to_directory(&source, &stage).unwrap();
    let expected = maintenance::backup(&stage, dir.path().join("candidate.vlite")).unwrap();
    let before = original.len() as u64;
    assert!(expected.file_bytes < before);
    assert_eq!(report["source_bytes"], before);
    assert_eq!(report["candidate_bytes"], expected.file_bytes);
    assert_eq!(report["saved_bytes"], before - expected.file_bytes);
    assert_eq!(
        report["history_floor_sequence"],
        backup["manifest"]["commits"].to_string()
    );
    assert!(report["elapsed_ms"].is_u64());
    assert_eq!(report["records"], 1);
    assert_eq!(report["graphs"], 1);
    assert_eq!(report["active_keys"], 2);
    assert_eq!(report["unmatched_keys"], 1);
    assert_eq!(report["memory_bindings"], 0);
    assert_eq!(report["memory_bindings_valid"], true);
    assert_eq!(report["orphan_bindings"], 0);
    assert_eq!(std::fs::read(source).unwrap(), original);
    assert_eq!(std::fs::read(manifest).unwrap(), sidecar);
    assert_eq!(
        std::fs::read(admin_dir.join("credentials.json")).unwrap(),
        keys
    );
    assert_eq!(std::fs::metadata(path).unwrap().len(), live_len);
    assert!(!admin_dir.join("next-startup").exists());
    assert!(!admin_dir.join("compaction").exists());
    assert_eq!(
        admin(&app, "GET", "/v1/admin/backups", None).await["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        admin(&app, "GET", "/v1/admin/backups/schedule", None).await,
        schedule
    );
    let (status, _) = call(&app, Some(&token), "GET", "/v1/collections/later", None).await;
    assert_eq!(status, StatusCode::OK);
    service.close().await.unwrap();
}

#[tokio::test]
async fn compaction_preview_refuses_unverified_or_changed_backups_without_repair() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let (service, app) = start(
        Database::create(dir.path().join("live.vlite"), 2).unwrap(),
        options(&admin_dir),
    );
    let backup = admin(&app, "POST", "/v1/admin/backups", None).await;
    let name = backup["name"].as_str().unwrap();
    let manifest = admin_dir.join(format!("{name}.manifest.json"));
    let original = std::fs::read(&manifest).unwrap();
    let result = preview(&app, name).await;
    assert_eq!(result["status"], "succeeded", "{result}");
    assert_eq!(result["report"]["saved_bytes"], 0);
    // A shared reader also holds a live database, not a closed backup.
    let reader = Database::open_read_only(admin_dir.join(name)).unwrap();
    let result = preview(&app, name).await;
    assert_eq!(result["error"]["code"], "verification_failed", "{result}");
    reader.close().unwrap();
    #[cfg(unix)]
    {
        let target = dir.path().join("other-manifest");
        std::fs::rename(&manifest, &target).unwrap();
        std::os::unix::fs::symlink(&target, &manifest).unwrap();
        let result = preview(&app, name).await;
        assert_eq!(result["error"]["code"], "verification_failed", "{result}");
        assert_eq!(std::fs::read(&target).unwrap(), original);
        std::fs::remove_file(&manifest).unwrap();
        std::fs::rename(target, &manifest).unwrap();
    }
    for (field, value) in [
        ("verified_unix_ms", Value::Null),
        ("collections", json!(1234)),
    ] {
        let mut bad = backup["manifest"].clone();
        bad[field] = value;
        std::fs::write(&manifest, bad.to_string()).unwrap();
        let result = preview(&app, name).await;
        assert_eq!(result["status"], "failed");
        assert_eq!(result["error"]["code"], "verification_failed");
        assert!(result.get("report").is_none());
        assert_eq!(std::fs::read_to_string(&manifest).unwrap(), bad.to_string());
    }
    let duplicate = String::from_utf8(original.clone())
        .unwrap()
        .replacen('{', "{\"bytes\":0,", 1);
    std::fs::write(&manifest, duplicate).unwrap();
    assert_eq!(
        preview(&app, name).await["error"]["code"],
        "verification_failed"
    );
    std::fs::remove_file(&manifest).unwrap();
    assert_eq!(
        preview(&app, name).await["error"]["code"],
        "verification_failed"
    );
    assert!(!manifest.exists());
    std::fs::write(&manifest, &original).unwrap();
    let mut corrupted = std::fs::read(admin_dir.join(name)).unwrap();
    *corrupted.last_mut().unwrap() ^= 1;
    std::fs::write(admin_dir.join(name), &corrupted).unwrap();
    assert_eq!(
        preview(&app, name).await["error"]["code"],
        "verification_failed"
    );
    assert_eq!(std::fs::read(manifest).unwrap(), original);
    assert_eq!(std::fs::read(admin_dir.join(name)).unwrap(), corrupted);
    service.close().await.unwrap();
}

#[tokio::test]
async fn compaction_preview_excludes_the_owned_file_before_reading_the_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let name = "backup-123.vlite";
    let owned = dir.path().join(name);
    let db = Database::create(&owned, 2).unwrap();
    // Embedders need not supply database_path. The name alone is not evidence.
    let (service, app) = start(db, options(dir.path()));
    let result = preview(&app, name).await;
    assert_eq!(result["error"]["code"], "active_database", "{result}");
    #[cfg(unix)]
    {
        let alias = "backup-456.vlite";
        std::fs::hard_link(&owned, dir.path().join(alias)).unwrap();
        let result = preview(&app, alias).await;
        assert_eq!(result["error"]["code"], "active_database", "{result}");
    }
    service.close().await.unwrap();
}

#[tokio::test]
async fn compaction_preview_is_unavailable_for_encrypted_owners_with_or_without_a_key() {
    for supply_key in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let key = EncryptionKey::from_bytes([1; 32]);
        let db = Database::create_with_options(
            dir.path().join("encrypted.vlite"),
            2,
            CreateOptions {
                encryption: Some(key.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let service = if supply_key {
            Service::try_new_with_encryption_key(db, key).unwrap()
        } else {
            Service::new(db)
        };
        let app =
            configured_admin_router(service.clone(), options(&dir.path().join("admin"))).unwrap();
        let caps = admin(&app, "GET", "/v1/capabilities", None).await;
        assert_eq!(caps["features"]["backup_compaction_preview"], false);
        let uri = "/v1/admin/backups/backup-123.vlite/compaction-preview";
        let (status, value) = call(&app, Some(ADMIN), "POST", uri, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(value["error"]["code"], "encrypted_compaction_unqualified");
        service.close().await.unwrap();
    }
}

#[tokio::test]
async fn compaction_preview_requires_authenticated_admin_and_a_generated_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (service, app) = start(
        v4(&dir.path().join("db.vlite")),
        options(&dir.path().join("admin")),
    );
    let (_, scoped) = credential(&app, &["*"], &["backup"], now_ms() + 600_000).await;
    let uri = "/v1/admin/backups/backup-123.vlite/compaction-preview";
    for method in ["POST", "GET"] {
        for token in [READER, scoped.as_str()] {
            let (status, _) = call(&app, Some(token), method, uri, Some(json!({}))).await;
            assert_eq!(status, StatusCode::FORBIDDEN);
        }
    }
    assert_eq!(
        call(&app, Some(ADMIN), "GET", uri, None).await.0,
        StatusCode::NOT_FOUND
    );
    for wrong in ["restore-123.vlite", "..%2Fdb.vlite"] {
        let route = format!("/v1/admin/backups/{wrong}/compaction-preview");
        let (status, _) = call(&app, Some(ADMIN), "POST", &route, Some(json!({}))).await;
        assert!(status.is_client_error());
    }
    let (status, _) = call(&app, Some(ADMIN), "POST", uri, Some(json!({"apply":true}))).await;
    assert!(status.is_client_error());
    let backup = admin(&app, "POST", "/v1/admin/backups", None).await;
    let result = preview(&app, backup["name"].as_str().unwrap()).await;
    assert_eq!(result["status"], "failed");
    assert_eq!(result["error"]["code"], "unsupported_source");
    service.close().await.unwrap();

    let (service, app) = start(
        v4(&dir.path().join("open.vlite")),
        ServerOptions {
            admin_directory: Some(dir.path().join("open-admin")),
            ..Default::default()
        },
    );
    for method in ["GET", "POST"] {
        let (status, value) = call(&app, None, method, uri, Some(json!({}))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(value["error"]["code"], "authentication_required");
    }
    service.close().await.unwrap();
}

#[tokio::test]
async fn backup_errors_are_counted_and_scheduling_requires_admin_directory() {
    let dir = tempfile::tempdir().unwrap();
    let (service, app) = start(
        v4(&dir.path().join("db.vlite")),
        ServerOptions {
            admin_token: Some(BearerToken::new(ADMIN).unwrap()),
            ..ServerOptions::default()
        },
    );
    let (status, error) = call(
        &app,
        Some(ADMIN),
        "PUT",
        "/v1/admin/backups/schedule",
        Some(json!({"enabled":true})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "admin_directory_disabled");
    let (status, _) = call(
        &app,
        Some(ADMIN),
        "POST",
        "/v1/admin/backups/schedule/run",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let metrics = admin(&app, "GET", "/metrics", None).await;
    assert_eq!(metrics["backup_failures_total"], 1);
    assert!(metrics["backup_last_failure_unix_ms"].is_u64());
    service.close().await.unwrap();
    // Startup validation rejects a schedule without a directory.
    let service = Service::new(v4(&dir.path().join("other.vlite")));
    assert!(
        configured_admin_router(
            service.clone(),
            ServerOptions {
                admin_token: Some(BearerToken::new(ADMIN).unwrap()),
                backup_interval: Some(Duration::from_secs(3600)),
                ..ServerOptions::default()
            },
        )
        .is_err()
    );
    service.close().await.unwrap();
}

#[tokio::test]
async fn auto_maintenance_is_off_by_default_bounded_and_rebuilds_stale_indexes() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = v4(&dir.path().join("db.vlite"));
    for id in 0..40u64 {
        db.put(id, &[id as f32, 1.0], b"").unwrap();
    }
    let (service, app) = start(db, options(&dir.path().join("admin")));
    let auto = admin(&app, "GET", "/v1/admin/maintenance/auto", None).await;
    assert_eq!(auto["config"]["enabled"], false);
    assert_eq!(auto["config"]["retry_backoff_initial_ms"], 0);
    assert_eq!(auto["config"]["retry_backoff_max_ms"], 0);
    assert_eq!(auto["state"]["worker_running"], false);
    for body in [
        json!({"retry_backoff_initial_ms":100}),
        json!({"retry_backoff_initial_ms":100,"retry_backoff_max_ms":50}),
        json!({"retry_backoff_initial_ms":0,"retry_backoff_max_ms":1}),
        json!({"retry_backoff_initial_ms":1,"retry_backoff_max_ms":3600001}),
    ] {
        let (status, _) = call(
            &app,
            Some(ADMIN),
            "PUT",
            "/v1/admin/maintenance/auto",
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let configured = admin(
        &app,
        "PUT",
        "/v1/admin/maintenance/auto",
        Some(json!({
            "retry_backoff_initial_ms":100,
            "retry_backoff_max_ms":500
        })),
    )
    .await;
    assert_eq!(configured["config"]["retry_backoff_initial_ms"], 100);
    assert_eq!(configured["config"]["retry_backoff_max_ms"], 500);
    admin(
        &app,
        "PUT",
        "/v1/admin/maintenance/auto",
        Some(json!({
            "retry_backoff_initial_ms":0,
            "retry_backoff_max_ms":0
        })),
    )
    .await;
    // No index yet: nothing to do.
    let tick = admin(&app, "POST", "/v1/admin/maintenance/auto/tick", None).await;
    assert_eq!(tick["result"]["action"], "idle");
    admin(&app, "POST", "/v1/index/hnsw", Some(json!({}))).await;
    let tick = admin(&app, "POST", "/v1/admin/maintenance/auto/tick", None).await;
    assert_eq!(tick["result"]["action"], "healthy", "{tick}");
    // Delete half the records: the stale ratio triggers a background rebuild
    // of the same identity, which a later tick publishes.
    for id in 0..20u64 {
        admin(&app, "DELETE", &format!("/v1/vectors/{id}"), None).await;
    }
    let tick = admin(&app, "POST", "/v1/admin/maintenance/auto/tick", None).await;
    assert_eq!(tick["result"]["action"], "rebuild_started", "{tick}");
    assert_eq!(tick["result"]["reason"], "stale_ratio");
    let status = admin(&app, "GET", "/v1/index/hnsw/maintenance", None).await;
    assert!(matches!(
        status["status"]["rebuild"]["phase"].as_str(),
        Some("building" | "cancelling" | "ready_to_publish" | "discard_pending")
    ));
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        let tick = admin(&app, "POST", "/v1/admin/maintenance/auto/tick", None).await;
        if tick["result"]["action"] == "published" {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "background rebuild did not publish: {tick}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let metrics = admin(&app, "GET", "/metrics", None).await;
    assert_eq!(metrics["hnsw_background_rebuilds_started_total"], 1);
    assert_eq!(metrics["hnsw_background_rebuilds_published_total"], 1);
    assert!(metrics["auto_maintenance_ticks_total"].as_u64().unwrap() >= 4);
    let status = admin(&app, "GET", "/v1/index/hnsw", None).await;
    assert_eq!(status["stale_nodes"], 0);

    // Long schedules keep periodic work out of the shutdown check on slow CI.
    // Validation and enabling start the worker; close stops and joins it.
    for body in [
        json!({"interval_secs":5}),
        json!({"stale_ratio":0}),
        json!({"min_recall":2}),
    ] {
        let (status, _) = call(
            &app,
            Some(ADMIN),
            "PUT",
            "/v1/admin/maintenance/auto",
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let auto = admin(
        &app,
        "PUT",
        "/v1/admin/maintenance/auto",
        Some(json!({"enabled":true,"interval_secs":3600})),
    )
    .await;
    assert_eq!(auto["state"]["worker_running"], true);
    let started = std::time::Instant::now();
    service.close().await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(120),
        "worker joined promptly"
    );
}

#[tokio::test]
async fn scheduled_workers_start_from_options_and_stop_on_close() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = v4(&dir.path().join("db.vlite"));
    db.put(1, &[1.0, 2.0], b"").unwrap();
    let service = Service::new(db);
    let app = configured_admin_router(
        service.clone(),
        ServerOptions {
            auto_maintenance_interval: Some(Duration::from_secs(3600)),
            backup_interval: Some(Duration::from_secs(3600)),
            ..options(&dir.path().join("admin"))
        },
    )
    .unwrap();
    let auto = admin(&app, "GET", "/v1/admin/maintenance/auto", None).await;
    assert_eq!(auto["config"]["enabled"], true);
    assert_eq!(auto["state"]["worker_running"], true);
    let schedule = admin(&app, "GET", "/v1/admin/backups/schedule", None).await;
    assert_eq!(schedule["config"]["enabled"], true);
    assert_eq!(schedule["config"]["interval_secs"], 3600);
    let started = std::time::Instant::now();
    service.close().await.unwrap();
    assert!(started.elapsed() < Duration::from_secs(120));
    // Closed: the database is unavailable and nothing restarts the worker.
    let (status, _) = call(&app, Some(ADMIN), "GET", "/v1/database", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let auto = admin(&app, "GET", "/v1/admin/maintenance/auto", None).await;
    assert_eq!(auto["state"]["worker_running"], false);
}

#[tokio::test]
async fn prometheus_metrics_and_slow_query_log_expose_counters_not_values() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = v4(&dir.path().join("db.vlite"));
    db.put(1, &[1.0, 2.0], b"").unwrap();
    let (service, app) = start(
        db,
        ServerOptions {
            slow_query_threshold: Some(Duration::from_nanos(1)),
            ..options(&dir.path().join("admin"))
        },
    );
    let (status, _) = call(
        &app,
        Some(READER),
        "POST",
        "/v1/search",
        Some(
            json!({"vector":[0.31415927,0.456],"k":1,"filter":[{"field":"lang","op":"eq",
            "value":{"type":"string","value":"needle-value"}}]}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let slow = admin(&app, "GET", "/v1/admin/diagnostics/slow-queries", None).await;
    assert_eq!(slow["capacity"], 256);
    let item = &slow["items"][0];
    assert_eq!(item["route"], "/v1/search");
    assert_eq!(item["mode"], "exact");
    assert_eq!(item["filter_fields"], json!(["lang"]));
    let text = slow.to_string();
    // A distinctive vector component: short substrings can collide with duration_ms.
    assert!(!text.contains("needle-value") && !text.contains("31415927"));
    // Read-only cannot read admin diagnostics.
    let (status, _) = call(
        &app,
        Some(READER),
        "GET",
        "/v1/admin/diagnostics/slow-queries",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, content_type, body) =
        raw(&app, Some(ADMIN), "GET", "/metrics?format=prometheus", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(content_type.starts_with("text/plain; version=0.0.4"));
    for needle in [
        "# TYPE vlite_requests_total counter",
        "vlite_slow_queries_total 1",
        "vlite_database_healthy 1",
        "vlite_searches_total{strategy=\"exact\"} 1",
        "vlite_collection_live_records{collection=\"default\"} 1",
        "vlite_format_version 4",
    ] {
        assert!(body.contains(needle), "{needle}\n{body}");
    }
    let (status, _) = call(&app, Some(ADMIN), "GET", "/metrics?format=xml", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let json = admin(&app, "GET", "/metrics", None).await;
    assert_eq!(json["slow_queries_total"], 1);
    assert_eq!(json["searches_by_strategy"]["exact"], 1);
    assert!(json["reclaimable_bytes_estimate"].is_u64());
    service.close().await.unwrap();
}

#[tokio::test]
async fn slow_query_diagnostics_use_the_collection_binding_not_the_name() {
    let dir = tempfile::tempdir().unwrap();
    let (service, app) = start(
        v4(&dir.path().join("db.vlite")),
        ServerOptions {
            slow_query_threshold: Some(Duration::from_nanos(1)),
            ..options(&dir.path().join("admin"))
        },
    );
    admin(
        &app,
        "POST",
        "/v1/collections",
        Some(json!({"name":"docs","dimensions":2})),
    )
    .await;
    let old_id = admin(&app, "GET", "/v1/collections/docs", None).await["id"].clone();
    let (_, token) = credential(
        &app,
        &["docs"],
        &["search", "diagnostics"],
        now_ms() + 600_000,
    )
    .await;
    let search = json!({"vector":[1,0],"k":1});
    let (status, _) = call(
        &app,
        Some(&token),
        "POST",
        "/v1/collections/docs/search",
        Some(search.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Drop and recreate with the same name; the admin searches the new one.
    admin(&app, "DELETE", "/v1/collections/docs", None).await;
    admin(
        &app,
        "POST",
        "/v1/collections",
        Some(json!({"name":"docs","dimensions":2})),
    )
    .await;
    admin(&app, "POST", "/v1/collections/docs/search", Some(search)).await;
    let all = admin(&app, "GET", "/v1/admin/diagnostics/slow-queries", None).await;
    assert_eq!(all["items"].as_array().unwrap().len(), 2);
    let (status, scoped) = call(
        &app,
        Some(&token),
        "GET",
        "/v1/admin/diagnostics/slow-queries",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{scoped}");
    let items = scoped["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        1,
        "recreated collection diagnostics never leak: {scoped}"
    );
    assert_eq!(items[0]["collection_id"], old_id);
    service.close().await.unwrap();
}

#[tokio::test]
async fn verification_rejects_manifests_whose_derived_metadata_was_altered() {
    let dir = tempfile::tempdir().unwrap();
    let admin_dir = dir.path().join("admin");
    let mut db = v4(&dir.path().join("db.vlite"));
    db.put(1, &[1.0, 2.0], b"").unwrap();
    let (service, app) = start(db, options(&admin_dir));
    let name = admin(&app, "POST", "/v1/admin/backups", None).await["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let path = admin_dir.join(format!("{name}.manifest.json"));
    let original = std::fs::read_to_string(&path).unwrap();
    let uri = format!("/v1/admin/backups/{name}/verify");
    assert_eq!(admin(&app, "POST", &uri, None).await["verified"], true);
    let mut failures = 0;
    for (field, value) in [
        ("lineage", json!("00000000deadbeef")),
        ("format_version", json!(3)),
        ("dimensions", json!(3)),
        ("live_records", json!(2)),
        ("commits", json!(99)),
        ("collections", json!([])),
    ] {
        let mut manifest: Value = serde_json::from_str(&original).unwrap();
        manifest[field] = value;
        std::fs::write(&path, manifest.to_string()).unwrap();
        let (status, error) = call(&app, Some(ADMIN), "POST", &uri, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{field}: {error}");
        assert_eq!(error["error"]["code"], "verification_failed");
        failures += 1;
        // The altered manifest is left as-is, never re-marked verified.
        let after: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after[field], manifest[field]);
    }
    std::fs::write(&path, b"{not json").unwrap();
    let (status, _) = call(&app, Some(ADMIN), "POST", &uri, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    failures += 1;
    std::fs::write(&path, &original).unwrap();
    assert_eq!(admin(&app, "POST", &uri, None).await["verified"], true);
    let metrics = admin(&app, "GET", "/metrics", None).await;
    assert_eq!(metrics["backup_verify_failures_total"], failures);
    service.close().await.unwrap();
}
