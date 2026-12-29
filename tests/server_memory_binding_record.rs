#![cfg(feature = "server")]
//! Binding records across restarts, through the real startup path
//! (`configured_admin_router`) on a file database: the receipt window,
//! generation and names a binding was given are kept in the bound graph and
//! checked against the file at each start (mapping section 4), a graph is
//! adopted only for the binding it was recorded for, and a database that holds
//! memory is never served raw because its bindings file is gone. Expectations
//! come from the 0.7.1 design note
//! (`docs/projects/roadmap/m71-memory-followups.md`, section 1), the adapter
//! mapping and the serving contract.

use std::{path::PathBuf, time::Duration};

use axum::{Router, body::Body, http::Request};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tower::ServiceExt;
use vlite::{
    CollectionSpec, Database, Expected, Metadata, MetadataValue,
    property_graph::GraphOp,
    server::{BearerToken, ServerOptions, Service, configured_admin_router},
};

const ADMIN: &str = "fake_binding_record_admin_token_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ID: &str = "abcdefghij27";
const SECRET: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const WINDOW: u64 = 86_400_000;
const CHANGED_WINDOW: &str =
    "a memory binding changed its graph, evidence collection or receipt window";
const NOT_ADVANCED: &str = "a memory binding changed without a higher generation";
const IN_USE: &str = "a memory binding resource already holds ordinary data";
const INVALID_RECORD: &str = "a memory binding record in the database is not valid";

fn bindings(generation: u64, window: u64, agent: &str) -> String {
    format!(
        r#"{{"version":"memory-bindings-v1","bindings":[{{"binding":"notes","tenant":"@root","generation":{generation},"state":"active","graph":"notes_graph","evidence_collection":"notes_ev","schema_version":"memory-schema-v1","ranking_version":"memory-ranking-v1","digest_version":"memory-request-v1","receipt_window_ms":{window},"grants":[{{"principal":"{ID}","scopes":[{{"agent":"{agent}"}}]}}]}}]}}"#
    )
}

/// The `bindings(generation, WINDOW, _)` entry with `grants` as its grants.
fn grant_bindings(generation: u64, grants: Value) -> String {
    let mut file: Value = serde_json::from_str(&bindings(generation, WINDOW, "a")).unwrap();
    file["bindings"][0]["grants"] = grants;
    file.to_string()
}

struct Rig {
    directory: TempDir,
    path: PathBuf,
}

impl Rig {
    /// A file database with the bound graph, the evidence collection, one
    /// unrelated graph, and a scoped credential for the bound resources.
    fn new() -> Self {
        let directory = TempDir::new().unwrap();
        let path = directory.path().join("memory.vlite");
        let mut db = Database::create(&path, 2).unwrap();
        db.create_graph("notes_graph").unwrap();
        db.create_graph("plain_graph").unwrap();
        db.create_collection(
            "notes_ev",
            CollectionSpec {
                dimensions: 2,
                settings: Default::default(),
            },
        )
        .unwrap();
        let evidence = db
            .collections()
            .unwrap()
            .into_iter()
            .find(|info| info.name == "notes_ev")
            .unwrap()
            .id;
        let credentials = json!({
            "schema": 1,
            "credentials": [{
                "id": ID,
                "name": "fake binding record credential",
                "all": false,
                "collections": [{"name": "notes_ev", "id": evidence}],
                "operations": ["read", "search", "write", "graph_read", "graph_write"],
                "graphs": ["notes_graph"],
                "lineage": format!("{:016x}", db.lineage().unwrap()),
                "secret_sha256": format!("{:x}", Sha256::digest(SECRET.as_bytes())),
                "created_unix_ms": 0,
                "expires_unix_ms": 9_999_999_999_999u64,
                "revoked_unix_ms": null,
                "rotated_from": null
            }]
        });
        std::fs::write(
            directory.path().join("credentials.json"),
            serde_json::to_vec(&credentials).unwrap(),
        )
        .unwrap();
        db.close().unwrap();
        Self { directory, path }
    }

    fn open(&self) -> Database {
        Database::open(&self.path).unwrap()
    }

    fn size(&self) -> u64 {
        std::fs::metadata(&self.path).unwrap().len()
    }

    /// One server start on the file; `file` is the bindings file text.
    async fn start(
        &self,
        file: Option<&str>,
        tweak: impl FnOnce(&mut ServerOptions),
    ) -> std::io::Result<(Router, Service)> {
        let memory_bindings_file = file.map(|text| {
            let path = self.directory.path().join("memory-bindings.json");
            std::fs::write(&path, text).unwrap();
            path
        });
        let service = Service::new(self.open());
        let mut options = ServerOptions {
            admin_token: Some(BearerToken::new(ADMIN).unwrap()),
            admin_directory: Some(self.directory.path().into()),
            memory_bindings_file,
            ..Default::default()
        };
        tweak(&mut options);
        match configured_admin_router(service.clone(), options) {
            Ok(router) => Ok((router, service)),
            Err(error) => {
                // A refused start leaves the file open until it is closed.
                service.close().await.unwrap();
                Err(error)
            }
        }
    }

    async fn run<T>(&self, file: Option<&str>, work: impl AsyncFnOnce(&Router) -> T) -> T {
        let (router, service) = self
            .start(file, |_| {})
            .await
            .expect("the start is accepted");
        let result = work(&router).await;
        service.close().await.unwrap();
        result
    }

    async fn refused(&self, file: Option<&str>) -> String {
        self.refused_with(file, |_| {}).await
    }

    async fn refused_with(
        &self,
        file: Option<&str>,
        tweak: impl FnOnce(&mut ServerOptions),
    ) -> String {
        match self.start(file, tweak).await {
            Ok(_) => panic!("the start must be refused"),
            Err(error) => error.to_string(),
        }
    }
}

async fn call(
    app: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> (u16, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(
            body.map(|body| serde_json::to_vec(body).unwrap())
                .unwrap_or_default(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn credential() -> String {
    format!("vlk_{ID}_{SECRET}")
}

async fn memory(app: &Router, operation: &str, body: &Value) -> (u16, Value) {
    call(
        app,
        "POST",
        &format!("/v1/memory/notes/{operation}"),
        &credential(),
        Some(body),
    )
    .await
}

fn remember_body(agent: &str, key: &str) -> Value {
    json!({
        "scope": {"agent": agent}, "idempotency_key": key, "deadline_ms": 5000,
        "items": [{
            "id": "e1", "kind": "entity", "content": "kept across restarts", "observed_at_ms": "90",
            "source": {"source_id": "s1", "source_kind": "caller"},
        }],
    })
}

fn record(db: &Database) -> Option<vlite::property_graph::NodeView> {
    db.graph("notes_graph")
        .unwrap()
        .get_node("binding:v1")
        .unwrap()
        .output
}

fn text(value: &str) -> MetadataValue {
    MetadataValue::String(value.into())
}

/// The routes that answer 403 `forbidden_scope` while anything is reserved
/// (SECURITY.md, Memory-bound resources): global metrics, graph guard
/// statistics, replication export, webhook list and status, imports and the
/// automatic-maintenance routes.
const AGGREGATE_ROUTES: [(&str, &str, Option<&str>); 11] = [
    ("GET", "/v1/imports/1", None),
    ("GET", "/v1/admin/replication/export", None),
    ("GET", "/v1/admin/maintenance/auto", None),
    ("GET", "/v1/admin/webhooks", None),
    ("GET", "/v1/admin/webhooks/not-a-real-id", None),
    ("GET", "/v1/admin/metrics/summary", None),
    ("GET", "/metrics", None),
    ("GET", "/v1/admin/graph/stats", None),
    ("PUT", "/v1/admin/maintenance/auto", Some("{}")),
    ("POST", "/v1/admin/maintenance/auto/tick", None),
    ("POST", "/v1/collections/notes_ev/imports", None),
];

#[tokio::test]
async fn compaction_preview_checks_the_backup_against_the_served_memory_bindings() {
    let rig = Rig::new();
    let backup = async |app: &Router| {
        let (status, body) = call(app, "POST", "/v1/admin/backups", ADMIN, None).await;
        assert_eq!(status, 201, "{body}");
        body["name"].as_str().unwrap().to_owned()
    };
    let old = rig.run(None, &backup).await;
    let file = bindings(1, WINDOW, "a");
    rig.run(Some(&file), async |app| {
        let request = remember_body("a", "keep");
        assert_eq!(memory(app, "remember", &request).await.0, 200);
        let current = backup(app).await;
        for (name, compatible) in [(old, false), (current, true)] {
            let path = format!("/v1/admin/backups/{name}/compaction-preview");
            let (status, _) = call(app, "POST", &path, ADMIN, Some(&json!({}))).await;
            assert_eq!(status, 202);
            let result = tokio::time::timeout(std::time::Duration::from_secs(15), async {
                loop {
                    let (status, body) = call(app, "GET", &path, ADMIN, None).await;
                    assert_eq!(status, 200, "{body}");
                    if body["status"] != "running" {
                        break body;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            assert_eq!(result["status"], "succeeded", "{result}");
            let report = &result["report"];
            assert_eq!(report["memory_bindings"], 1);
            assert_eq!(report["memory_bindings_valid"], compatible);
            assert_eq!(report["orphan_bindings"].is_null(), !compatible);
            assert_eq!(report["active_keys"], 1);
            assert_eq!(report["unmatched_keys"], 0);
            for private in ["notes_graph", "notes_ev", ID, SECRET] {
                assert!(!result.to_string().contains(private));
            }
        }
        let (status, replay) = memory(app, "remember", &request).await;
        assert_eq!(status, 200, "{replay}");
        assert_eq!(replay["replayed"], true);
    })
    .await;
}

#[tokio::test]
async fn the_first_start_records_the_binding_and_a_restart_changes_nothing() {
    let rig = Rig::new();
    let file = bindings(1, WINDOW, "a");
    rig.run(Some(&file), async |_| {}).await;
    let db = rig.open();
    let node = record(&db).expect("the record");
    assert_eq!(
        node.labels.iter().collect::<Vec<_>>(),
        ["VliteMemoryBinding"]
    );
    assert_eq!(node.properties["binding"], text("notes"));
    assert_eq!(node.properties["generation"], text("1"));
    assert_eq!(
        node.properties["receipt_window_ms"],
        text(&WINDOW.to_string())
    );
    assert_eq!(node.properties["graph"], text("notes_graph"));
    assert_eq!(node.properties["evidence"], text("notes_ev"));
    db.close().unwrap();
    // Opening the file at the same point, a restart with the same file
    // writes nothing: the record node is exactly the same node.
    rig.run(Some(&file), async |_| {}).await;
    let again = rig.open();
    assert_eq!(record(&again), Some(node));
    again.close().unwrap();
}

#[tokio::test]
async fn a_retry_after_a_restart_still_replays_and_a_changed_window_is_refused() {
    let rig = Rig::new();
    let file = bindings(1, WINDOW, "a");
    let first = rig
        .run(Some(&file), async |app| {
            let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["replayed"], false);
            body
        })
        .await;
    // The retry after the restart is inside its window and answers from the receipt.
    rig.run(Some(&file), async |app| {
        let (status, retry) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{retry}");
        assert_eq!(retry["replayed"], true);
        assert_eq!(retry["receipt"], first["receipt"]);
    })
    .await;
    // A changed window would turn that retry into idempotency_conflict, so the
    // start is refused, names nothing, and leaves the file as it was.
    let size = rig.size();
    for window in [WINDOW + 1, WINDOW - 1, 1] {
        let message = rig.refused(Some(&bindings(1, window, "a"))).await;
        assert_eq!(message, CHANGED_WINDOW);
        assert!(!message.contains("notes"));
        assert_eq!(rig.size(), size, "a refused start writes nothing");
    }
    rig.run(Some(&file), async |app| {
        let (status, retry) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{retry}");
        assert_eq!(retry["replayed"], true);
    })
    .await;
}

#[tokio::test]
async fn new_grants_need_a_higher_generation_and_the_old_scope_stops_working() {
    let rig = Rig::new();
    rig.run(Some(&bindings(1, WINDOW, "a")), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
    })
    .await;
    // Different grants under the same generation are refused.
    assert_eq!(
        rig.refused(Some(&bindings(1, WINDOW, "b"))).await,
        NOT_ADVANCED
    );
    // Under the next generation the new scope is provisioned and the old one is gone.
    rig.run(Some(&bindings(2, WINDOW, "b")), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("b", "k2")).await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = memory(app, "remember", &remember_body("a", "k3")).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["error"]["code"], "forbidden_scope");
    })
    .await;
    // A generation that goes back is refused, with its grants or without.
    assert_eq!(
        rig.refused(Some(&bindings(1, WINDOW, "b"))).await,
        "a memory binding changed its generation without another change"
    );
    assert_eq!(
        rig.refused(Some(&bindings(1, WINDOW, "a"))).await,
        NOT_ADVANCED
    );
    let db = rig.open();
    assert_eq!(record(&db).unwrap().properties["generation"], text("2"));
    db.close().unwrap();
}

/// The (status, `error.code`) of the raw graph and evidence collection reads
/// for the memory credential.
async fn raw_reads(app: &Router) -> Vec<(u16, Value)> {
    let mut answers = Vec::new();
    for path in ["/v1/graphs/notes_graph", "/v1/collections/notes_ev"] {
        let (status, body) = call(app, "GET", path, &credential(), None).await;
        assert_ne!(status, 200, "{path}: {body}");
        answers.push((status, body["error"]["code"].clone()));
    }
    answers
}

#[tokio::test]
async fn a_read_only_scope_needs_a_higher_generation_and_then_refuses_writes() {
    let rig = Rig::new();
    let writer = json!([{"principal": ID, "scopes": [{"agent": "a"}]}]);
    let before = rig
        .run(Some(&grant_bindings(1, writer.clone())), async |app| {
            let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
            assert_eq!(status, 200, "{body}");
            raw_reads(app).await
        })
        .await;
    // Adding a read scope under the same generation is refused.
    let reader = json!([{"principal": ID, "scopes": [{"agent": "b"}],
        "read_scopes": [{"agent": "a"}]}]);
    let size = rig.size();
    assert_eq!(
        rig.refused(Some(&grant_bindings(1, reader.clone()))).await,
        NOT_ADVANCED
    );
    assert_eq!(rig.size(), size, "a refused start writes nothing");
    // Under the next generation `a` is read-only: recall finds e1, a write or
    // a replay of the old write is refused.
    let after = rig
        .run(Some(&grant_bindings(2, reader)), async |app| {
            let (status, body) = memory(app, "remember", &remember_body("a", "k2")).await;
            assert_eq!(status, 403, "{body}");
            assert_eq!(body["error"]["code"], "forbidden_scope");
            let recall = json!({"scope": {"agent": "a"}, "entity_seeds": ["e1"]});
            let (status, body) = memory(app, "recall", &recall).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body["memories"][0]["id"], "e1", "{body}");
            let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
            assert_eq!(status, 403, "{body}");
            assert_eq!(body["error"]["code"], "forbidden_scope");
            let (status, body) = memory(app, "remember", &remember_body("b", "k3")).await;
            assert_eq!(status, 200, "{body}");
            raw_reads(app).await
        })
        .await;
    assert_eq!(before, after, "a read scope opens no raw access");
    // Removing the read scope under a higher generation removes the read.
    let only_b = json!([{"principal": ID, "scopes": [{"agent": "b"}]}]);
    rig.run(Some(&grant_bindings(3, only_b)), async |app| {
        let recall = json!({"scope": {"agent": "a"}, "entity_seeds": ["e1"]});
        let (status, body) = memory(app, "recall", &recall).await;
        assert_eq!(status, 403, "{body}");
        assert_eq!(body["error"]["code"], "forbidden_scope");
    })
    .await;
    // Raw access never comes with read scopes.
    let raw = json!([{"principal": ID, "scopes": [{"agent": "b"}],
        "read_scopes": [{"agent": "a"}], "raw_access": true}]);
    assert_eq!(
        rig.refused(Some(&grant_bindings(4, raw))).await,
        "memory bindings file is invalid"
    );
    let db = rig.open();
    assert_eq!(record(&db).unwrap().properties["generation"], text("3"));
    db.close().unwrap();
}

#[tokio::test]
async fn an_explicit_empty_read_scopes_keeps_the_digest_and_needs_no_new_generation() {
    let rig = Rig::new();
    let plain = json!([{"principal": ID, "scopes": [{"agent": "a"}]}]);
    rig.run(Some(&grant_bindings(1, plain)), async |_| {}).await;
    let db = rig.open();
    let node = record(&db).unwrap();
    db.close().unwrap();
    let empty = json!([{"principal": ID, "scopes": [{"agent": "a"}], "read_scopes": []}]);
    rig.run(Some(&grant_bindings(1, empty)), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
    })
    .await;
    let db = rig.open();
    let kept = record(&db).unwrap();
    assert_eq!(kept.revision, node.revision, "the record is not rewritten");
    assert_eq!(kept.properties, node.properties);
    assert_eq!(kept.properties["generation"], text("1"));
    db.close().unwrap();
}

#[tokio::test]
async fn removing_the_bindings_file_keeps_the_memory_reserved() {
    let rig = Rig::new();
    let file = bindings(1, WINDOW, "a");
    rig.run(Some(&file), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
    })
    .await;
    // No file: the database still holds a record, so its graph and evidence
    // collection stay reserved, with no grants, and no memory route is served.
    rig.run(None, async |app| {
        let (status, body) = call(app, "GET", "/v1/graphs/notes_graph", ADMIN, None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (409, &json!("graph_not_found")),
            "{body}"
        );
        let (status, body) = call(app, "GET", "/v1/collections/notes_ev", ADMIN, None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (404, &json!("collection_not_found")),
            "{body}"
        );
        let (status, body) = call(app, "GET", "/v1/graphs", ADMIN, None).await;
        assert_eq!(status, 200, "{body}");
        let names: Vec<&str> = body["graphs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|graph| graph["name"].as_str())
            .collect();
        assert!(!names.contains(&"notes_graph"), "{names:?}");
        assert!(names.contains(&"plain_graph"), "{names:?}");
        let (status, _) = call(app, "GET", "/v1/graphs/plain_graph", ADMIN, None).await;
        assert_eq!(status, 200);
        let recall = json!({"scope": {"agent": "a"}, "entity_seeds": ["e1"]});
        let (status, _) = call(app, "POST", "/v1/memory/notes/recall", ADMIN, Some(&recall)).await;
        assert_eq!(status, 404, "memory routes are not mounted without a file");
        // The refusals that protect a reservation apply to a reservation that
        // only the database holds (SECURITY.md, Memory-bound resources).
        for (method, path, body) in AGGREGATE_ROUTES {
            let body = body.map(|text| serde_json::from_str::<Value>(text).unwrap());
            let (status, error) = call(app, method, path, ADMIN, body.as_ref()).await;
            assert_eq!(status, 403, "{method} {path}");
            assert_eq!(error["error"]["code"], "forbidden_scope", "{method} {path}");
        }
    })
    .await;
    // The listeners that cannot enforce the reservation refuse to start.
    let grpc = rig
        .refused_with(None, |options| options.grpc_enabled = true)
        .await;
    assert_eq!(
        grpc,
        "gRPC listener is disabled while the database holds reserved memory resources"
    );
    let maintenance = rig
        .refused_with(None, |options| {
            options.auto_maintenance_interval = Some(Duration::from_secs(60));
        })
        .await;
    assert_eq!(
        maintenance,
        "automatic index maintenance is disabled while the database holds reserved memory resources"
    );
    // With the file again everything is where it was.
    rig.run(Some(&file), async |app| {
        let (status, body) = memory(
            app,
            "recall",
            &json!({"scope": {"agent": "a"}, "entity_seeds": ["e1"]}),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["memories"][0]["id"], "e1");
        assert_eq!(body["memories"][0]["content"], "kept across restarts");
    })
    .await;
}

#[tokio::test]
async fn a_database_that_never_held_memory_starts_as_before_with_any_listener() {
    let rig = Rig::new();
    let (router, service) = rig
        .start(None, |options| {
            options.auto_maintenance_interval = Some(Duration::from_secs(60));
        })
        .await
        .expect("no records, no reservation");
    let (status, _) = call(&router, "GET", "/v1/graphs/notes_graph", ADMIN, None).await;
    assert_eq!(status, 200);
    // Nothing is reserved, so the aggregate routes are served as before.
    for path in [
        "/metrics",
        "/v1/admin/metrics/summary",
        "/v1/admin/graph/stats",
        "/v1/admin/webhooks",
    ] {
        let (status, body) = call(&router, "GET", path, ADMIN, None).await;
        assert_eq!(status, 200, "{path}: {body}");
    }
    service.close().await.unwrap();
    let (router, service) = rig
        .start(None, |options| options.grpc_enabled = true)
        .await
        .expect("no records, no reservation");
    drop(router);
    service.close().await.unwrap();
}

#[tokio::test]
async fn a_corrupt_record_refuses_startup_with_or_without_a_file() {
    let rig = Rig::new();
    let file = bindings(1, WINDOW, "a");
    rig.run(Some(&file), async |_| {}).await;
    let mut db = rig.open();
    let node = record(&db).unwrap();
    let mut properties: Metadata = node.properties.clone();
    properties.insert("extra".into(), text("x"));
    db.graph_mut("notes_graph")
        .unwrap()
        .write_batch(&[GraphOp::UpsertNode {
            key: "binding:v1".into(),
            labels: vec!["VliteMemoryBinding".into()],
            properties,
            expected: Expected::Revision(node.revision),
        }])
        .unwrap();
    db.close().unwrap();
    assert_eq!(rig.refused(Some(&file)).await, INVALID_RECORD);
    assert_eq!(rig.refused(None).await, INVALID_RECORD);
}

#[tokio::test]
async fn a_forged_scope_label_does_not_make_an_ordinary_graph_adoptable() {
    let rig = Rig::new();
    let mut db = rig.open();
    db.graph_mut("notes_graph")
        .unwrap()
        .write_batch(&[
            GraphOp::CreateNode {
                key: "ordinary".into(),
                labels: vec!["Person".into()],
                properties: Metadata::new(),
            },
            GraphOp::CreateNode {
                key: "scope:v1:forged".into(),
                labels: vec!["VliteMemoryScope".into()],
                properties: Metadata::new(),
            },
        ])
        .unwrap();
    db.close().unwrap();
    assert_eq!(rig.refused(Some(&bindings(1, WINDOW, "a"))).await, IN_USE);
}

#[tokio::test]
async fn a_graph_adopted_before_records_existed_is_adopted_once_and_gets_its_record() {
    let rig = Rig::new();
    let file = bindings(1, WINDOW, "a");
    rig.run(Some(&file), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
    })
    .await;
    // What the first release left behind: memory nodes, no record.
    let mut db = rig.open();
    let node = record(&db).unwrap();
    db.graph_mut("notes_graph")
        .unwrap()
        .delete_node("binding:v1", Expected::Revision(node.revision))
        .unwrap();
    assert!(record(&db).is_none());
    // Evidence loaded before it was attached does not stop the upgrade.
    db.collection_mut("notes_ev")
        .unwrap()
        .put(7, &[1.0, 0.0], b"loaded before it was attached")
        .unwrap();
    db.close().unwrap();
    rig.run(Some(&file), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(
            body["replayed"], true,
            "the memory is the one that was kept"
        );
    })
    .await;
    let db = rig.open();
    let recorded = record(&db).expect("the upgrade wrote the record");
    assert_eq!(recorded.properties["binding"], text("notes"));
    assert_eq!(recorded.properties["generation"], text("1"));
    db.close().unwrap();
}

/// A record as design note 1.1 spells it, for a binding that was retired long
/// ago with a short receipt window.
fn retired_record(binding: &str, graph: &str, evidence: &str) -> Metadata {
    let mut properties = Metadata::new();
    for (name, value) in [
        ("record_schema", "memory-binding-record:v1"),
        ("tenant", "@root"),
        ("binding", binding),
        ("generation", "3"),
        ("state", "retired"),
        ("retired_at_ms", "1000"),
        ("graph", graph),
        ("evidence", evidence),
        ("memory_schema", "memory-schema-v1"),
        ("ranking_version", "memory-ranking-v1"),
        ("request_digest_version", "memory-request-v1"),
        ("receipt_window_ms", "1000"),
    ] {
        properties.insert(name.into(), text(value));
    }
    properties.insert(
        "grants_digest".into(),
        text(&format!("v1:{}", "0".repeat(64))),
    );
    properties
}

#[tokio::test]
async fn a_valid_removal_leaves_the_removed_entrys_resources_reserved() {
    let rig = Rig::new();
    let mut db = rig.open();
    db.create_graph("gone_graph").unwrap();
    db.create_collection(
        "gone_ev",
        CollectionSpec {
            dimensions: 2,
            settings: Default::default(),
        },
    )
    .unwrap();
    let planted = retired_record("gone", "gone_graph", "gone_ev");
    db.graph_mut("gone_graph")
        .unwrap()
        .write_batch(&[GraphOp::CreateNode {
            key: "binding:v1".into(),
            labels: vec!["VliteMemoryBinding".into()],
            properties: planted.clone(),
        }])
        .unwrap();
    db.close().unwrap();
    // The file does not name `gone`: it was retired at 1000 and its window of
    // 1000 ms ended long ago, so dropping it is allowed (mapping rule 5).
    rig.run(Some(&bindings(1, WINDOW, "a")), async |app| {
        let (status, body) = memory(app, "remember", &remember_body("a", "k1")).await;
        assert_eq!(status, 200, "{body}");
        let (status, body) = call(app, "GET", "/v1/graphs/gone_graph", ADMIN, None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (409, &json!("graph_not_found")),
            "{body}"
        );
        let (status, body) = call(app, "GET", "/v1/collections/gone_ev", ADMIN, None).await;
        assert_eq!(
            (status, &body["error"]["code"]),
            (404, &json!("collection_not_found")),
            "{body}"
        );
        let (status, body) = call(app, "GET", "/v1/graphs", ADMIN, None).await;
        assert_eq!(status, 200, "{body}");
        let names: Vec<&str> = body["graphs"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|graph| graph["name"].as_str())
            .collect();
        assert!(!names.contains(&"gone_graph"), "{names:?}");
        assert!(names.contains(&"plain_graph"), "{names:?}");
    })
    .await;
    // Its record is never touched, and the reservation outlives the next start.
    let db = rig.open();
    let kept = db
        .graph("gone_graph")
        .unwrap()
        .get_node("binding:v1")
        .unwrap()
        .output
        .expect("the removed entry's record is still there");
    assert_eq!(kept.properties, planted);
    db.close().unwrap();
    rig.run(Some(&bindings(1, WINDOW, "a")), async |app| {
        let (status, _) = call(app, "GET", "/v1/graphs/gone_graph", ADMIN, None).await;
        assert_eq!(status, 409);
    })
    .await;
}
