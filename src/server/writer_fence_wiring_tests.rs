use super::authority::{AuthorityStore, Record};
use super::cloud_backup::fake::{Fault, Memory, Op};
use super::writer_fence::{State as FenceState, WriterFence};
use super::*;
use axum::{body::Body, http::Request};
use tower::ServiceExt;

const KEY: &str = "test/authority.json";

fn service() -> Service {
    Service::new(Database::create_in_memory(1, crate::CreateOptions::default()).unwrap())
}

fn count_gets(memory: &Arc<Memory>, count: Arc<AtomicU64>) {
    let weak = Arc::downgrade(memory);
    memory.hook(Op::Get, KEY, move || {
        count.fetch_add(1, Ordering::SeqCst);
        if let Some(memory) = weak.upgrade() {
            count_gets(&memory, count);
        }
    });
}

fn setup() -> (Arc<Memory>, WriterFence, Arc<AtomicU64>) {
    let memory = Arc::new(Memory::default());
    let store = AuthorityStore::new(memory.clone(), "test/".into());
    let prepared = store
        .create("installation", "scope", "0123456789abcdef")
        .unwrap();
    let (claim, _) = store.claim(&prepared, 1).unwrap();
    let fence = WriterFence::new(store, claim);
    fence.transition(FenceState::Recovering).unwrap();
    fence.transition(FenceState::Serving).unwrap();
    let gets = Arc::new(AtomicU64::new(0));
    count_gets(&memory, gets.clone());
    (memory, fence, gets)
}

fn writer(fence: WriterFence, group: bool) -> Service {
    let service = service().with_serve_mode(ServeMode::Writer).unwrap();
    let service = if group {
        service
            .with_group_commit(GroupCommitConfig::default())
            .unwrap()
    } else {
        service
    };
    service.with_writer_fence(fence).unwrap()
}

fn change(memory: &Memory) {
    let mut record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
    record.epoch += 1;
    memory.set_raw(KEY, &serde_json::to_vec(&record).unwrap());
}

async fn call(
    router: &Router,
    method: &str,
    path: &str,
    body: &str,
) -> (StatusCode, HeaderMap, Value) {
    let response = router
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        headers,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
    )
}

#[track_caller]
fn error(response: &(StatusCode, HeaderMap, Value), status: StatusCode, code: &str) {
    assert_eq!(response.0, status, "{:?}", response.2);
    assert_eq!(response.2["error"]["code"], code, "{:?}", response.2);
    assert!(response.1.contains_key("x-vlite-epoch"));
}

#[tokio::test]
async fn disabled_fence_adds_no_header_and_no_store_reads() {
    let (_memory, _unused_fence, gets) = setup();
    for mode in [ServeMode::Standalone, ServeMode::Writer] {
        let router = router(service().with_serve_mode(mode).unwrap());
        for (method, path, body) in [
            ("PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#),
            ("GET", "/v1/admin/serve-status", ""),
            ("GET", "/v1/vectors/1", ""),
        ] {
            let (status, headers, body) = call(&router, method, path, body).await;
            assert!(status.is_success(), "{body}");
            assert!(!headers.contains_key("x-vlite-epoch"));
            if path.ends_with("serve-status") {
                assert!(body["epoch"].is_null());
            }
        }
    }
    assert_eq!(gets.load(Ordering::SeqCst), 0);
}

#[test]
fn with_writer_fence_refuses_standalone_and_reader() {
    let (_, fence, _) = setup();
    for mode in [ServeMode::Standalone, ServeMode::Reader] {
        let mut service = service();
        Arc::get_mut(&mut service.serve).unwrap().mode = mode;
        let error = service.with_writer_fence(fence.clone()).err().unwrap();
        assert_eq!(
            error.to_string(),
            "writer authority needs --serve-mode writer"
        );
    }
}

#[test]
fn successor_shares_the_latched_fence() {
    let (_, fence, _) = setup();
    let service = writer(fence.clone(), false);
    let next = service
        .successor(Database::create_in_memory(1, crate::CreateOptions::default()).unwrap())
        .unwrap();
    fence.transition(FenceState::Fenced).unwrap();
    assert_eq!(next.writer_fence.state(), FenceState::Fenced);
    assert_eq!(next.writer_exit_code(), Some(1));
}

#[tokio::test]
async fn serving_fence_stamps_epoch_on_success_and_error() {
    let (_, fence, _) = setup();
    let epoch = fence.epoch().unwrap().to_string();
    let router = authenticated_router(
        writer(fence, false),
        BearerToken::new("writer-test-token-0123456789abcdef").unwrap(),
    );
    for path in ["/health", "/v1/vectors/1", "/ready"] {
        let (_, headers, _) = call(&router, "GET", path, "").await;
        assert_eq!(headers["x-vlite-epoch"], epoch);
    }
}

async fn mutation_checks(group: bool) {
    let (_, fence, gets) = setup();
    let router = router(writer(fence, group));
    for id in 1..=2 {
        let response = call(
            &router,
            "PUT",
            &format!("/v1/vectors/{id}"),
            r#"{"vector":[1.0]}"#,
        )
        .await;
        assert!(response.0.is_success(), "{:?}", response.2);
        assert_eq!(gets.load(Ordering::SeqCst), id * 2);
    }
}

#[tokio::test]
async fn mutation_reads_authority_before_commit_and_before_ack() {
    mutation_checks(false).await;
}

#[tokio::test]
async fn group_commit_mutation_is_gated() {
    mutation_checks(true).await;
}

#[tokio::test]
async fn unavailable_before_commit_refuses_without_mutation() {
    for group in [false, true] {
        let (memory, fence, _) = setup();
        let router = router(writer(fence, group));
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        let response = call(&router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
        error(
            &response,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
        assert_eq!(
            call(&router, "GET", "/v1/vectors/1", "").await.0,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn unavailable_after_commit_answers_write_outcome_unknown() {
    for group in [false, true] {
        let (memory, fence, gets) = setup();
        let service = writer(fence.clone(), group);
        let router = router(service.clone());
        memory.fault(Op::Get, KEY, Fault::Refuse, 1, 1);
        let response = call(&router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
        error(&response, StatusCode::BAD_GATEWAY, "write_outcome_unknown");
        assert_eq!(gets.load(Ordering::SeqCst), 2);
        assert!(
            service
                .run_read(|db| Ok(db.get(1)?.is_some()))
                .await
                .unwrap()
        );
        assert_eq!(fence.exit_code(), Some(1));
    }
}

#[tokio::test]
async fn higher_epoch_fences_and_refuses_everything() {
    let (memory, fence, gets) = setup();
    let service = writer(fence.clone(), false);
    let router = router(service.clone());
    let stop = fence.stop_signal().unwrap();
    change(&memory);
    let response = call(&router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
    error(
        &response,
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_authority_unavailable",
    );
    for path in ["/v1/vectors/1", "/v1/database", "/ready"] {
        error(
            &call(&router, "GET", path, "").await,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
    }
    assert!(service.run_read(|_| Ok(())).await.is_err());
    assert!(*stop.borrow());
    assert_eq!(fence.exit_code(), Some(1));
    assert_eq!(gets.load(Ordering::SeqCst), 1);
    for path in ["/health", "/metrics", "/v1/admin/serve-status"] {
        let response = call(&router, "GET", path, "").await;
        assert!(response.0.is_success(), "{path}: {:?}", response.2);
    }
}

fn bypass_router<H, T>(service: Service, handler: H) -> Router
where
    H: axum::handler::Handler<T, Service>,
    T: 'static,
{
    Router::new()
        .route("/v1/batches", post(handler))
        .layer(middleware::from_fn_with_state(service.clone(), observe))
        .with_state(service)
}

#[tokio::test]
async fn fenced_latch_suppresses_success_without_receipt() {
    let (_, fence, _) = setup();
    let service = writer(fence.clone(), false);
    let router = bypass_router(service, move || async move {
        fence.transition(FenceState::Fenced).unwrap();
        StatusCode::OK
    });
    error(
        &call(&router, "POST", "/v1/batches", "").await,
        StatusCode::BAD_GATEWAY,
        "write_outcome_unknown",
    );
}

#[tokio::test]
async fn encrypted_ack_requires_a_receipt_and_rejects_non_database_mutations() {
    let (_, fence, _) = setup();
    let mut service = writer(fence, false);
    service.archive_before_ack = true;
    let router = bypass_router(service.clone(), || async { StatusCode::OK });
    error(
        &call(&router, "POST", "/v1/batches", "").await,
        StatusCode::BAD_GATEWAY,
        "write_outcome_unknown",
    );
    async fn unexpected() -> StatusCode {
        panic!("must not dispatch");
    }
    let router = Router::new()
        .route("/v1/admin/cloud-backup/run", post(unexpected))
        .route("/v1/auth/login", post(unexpected))
        .layer(middleware::from_fn_with_state(service.clone(), observe))
        .with_state(service);
    for path in ["/v1/admin/cloud-backup/run", "/v1/auth/login"] {
        error(
            &call(&router, "POST", path, "").await,
            StatusCode::FORBIDDEN,
            "archive_ack_unsupported",
        );
    }
}

#[tokio::test]
async fn response_barrier_checks_routes_without_receipts() {
    let (memory, fence, gets) = setup();
    let router = bypass_router(writer(fence, false), || async { StatusCode::OK });
    assert!(
        call(&router, "POST", "/v1/batches", "")
            .await
            .0
            .is_success()
    );
    assert_eq!(gets.load(Ordering::SeqCst), 1);
    memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
    error(
        &call(&router, "POST", "/v1/batches", "").await,
        StatusCode::BAD_GATEWAY,
        "write_outcome_unknown",
    );
}

#[tokio::test]
async fn fenced_latch_suppresses_success_with_receipt() {
    let (_, fence, gets) = setup();
    let service = writer(fence.clone(), false);
    let router = bypass_router(service.clone(), move || {
        let service = service.clone();
        let fence = fence.clone();
        async move {
            service.run(|_| Ok(())).await.unwrap();
            fence.transition(FenceState::Fenced).unwrap();
            StatusCode::OK
        }
    });
    error(
        &call(&router, "POST", "/v1/batches", "").await,
        StatusCode::BAD_GATEWAY,
        "write_outcome_unknown",
    );
    assert_eq!(gets.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn signal_drain_does_not_reopen_fenced_gate() {
    let (_, fence, _) = setup();
    let service = writer(fence.clone(), false);
    fence.transition(FenceState::Fenced).unwrap();
    service.begin_drain();
    assert_eq!(fence.state(), FenceState::Fenced);
    service.begin_writer_drain().unwrap();
    assert_eq!(fence.state(), FenceState::Draining);
    let router = router(service.clone());
    error(
        &call(&router, "GET", "/ready", "").await,
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_authority_unavailable",
    );
    service.writer_stopped().unwrap();
    assert_eq!(fence.state(), FenceState::Stopped);
    assert_eq!(service.writer_exit_code(), Some(1));
}

#[tokio::test]
async fn validation_errors_are_preserved() {
    for group in [false, true] {
        let (_, fence, _) = setup();
        let router = router(writer(fence, group));
        let plain = router_for_validation();
        for body in [r#"{"vector":[]}"#, "{"] {
            let baseline = call(&plain, "PUT", "/v1/vectors/1", body).await;
            let response = call(&router, "PUT", "/v1/vectors/1", body).await;
            assert!(response.0.is_client_error());
            assert_eq!(response.0, baseline.0);
            assert_eq!(response.2["error"]["code"], baseline.2["error"]["code"]);
        }
    }
}

fn router_for_validation() -> Router {
    router(service())
}

#[tokio::test]
async fn read_routes_do_not_read_authority_while_serving() {
    let (_, fence, gets) = setup();
    let epoch = fence.epoch().unwrap();
    let router = router(writer(fence, false));
    for (method, path, body) in [
        ("GET", "/health", ""),
        ("GET", "/ready", ""),
        ("GET", "/v1/database", ""),
        ("GET", "/v1/admin/serve-status", ""),
        ("POST", "/v1/search", r#"{"vector":[1.0],"k":1}"#),
    ] {
        let response = call(&router, method, path, body).await;
        assert!(response.0.is_success(), "{path}: {:?}", response.2);
        if path == "/ready" {
            assert_eq!(response.2["status"], "ready");
            assert_eq!(response.2["mode"], "writer");
            assert_eq!(response.2["epoch"], epoch);
        } else if path.ends_with("serve-status") {
            assert_eq!(response.2["epoch"], epoch);
        }
    }
    assert_eq!(gets.load(Ordering::SeqCst), 0);
}

/// DD-009 S3 (b): a disposable writer's router serves no tenant data until
/// this attempt's first baseline is confirmed: no read, write or readiness,
/// while diagnostics stay available and no request reads the authority. An
/// ownership recheck opens nothing; the confirmed baseline does.
#[tokio::test]
async fn disposable_router_serves_no_data_before_its_first_baseline() {
    use super::writer_fence::admission::{
        Budget,
        tests::{disposable_fence, receipt},
    };
    for group in [false, true] {
        let memory = Arc::new(Memory::default());
        let budget = Budget {
            commits: 8,
            bytes: 1 << 20,
        };
        let (store, claim, fence) = disposable_fence(&memory, budget, 9);
        let gets = Arc::new(AtomicU64::new(0));
        count_gets(&memory, gets.clone());
        let service = writer(fence.clone(), group);
        let router = router(service.clone());
        for recheck in [false, true] {
            if recheck {
                fence.verify_before_commit().unwrap();
            }
            for (method, path, body) in [
                ("PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#),
                ("GET", "/v1/vectors/1", ""),
                ("POST", "/v1/search", r#"{"vector":[1.0],"k":1}"#),
                ("GET", "/v1/database", ""),
                ("GET", "/ready", ""),
            ] {
                error(
                    &call(&router, method, path, body).await,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_archive_not_ready",
                );
            }
            for path in ["/health", "/metrics", "/v1/admin/serve-status"] {
                let response = call(&router, "GET", path, "").await;
                assert!(response.0.is_success(), "{path}: {:?}", response.2);
            }
            assert_eq!(gets.load(Ordering::SeqCst), u64::from(recheck), "{group}");
        }
        let sequence = service.database.read().unwrap().as_ref().unwrap().sequence;
        fence.begin_ledger(sequence).unwrap();
        let cut = fence.cut_snapshot(sequence).unwrap();
        fence
            .confirm_snapshot(&cut, &receipt(&store, &claim, cut.sequence(), 1))
            .unwrap();
        let before = gets.load(Ordering::SeqCst);
        let response = call(&router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
        assert!(response.0.is_success(), "{group}: {:?}", response.2);
        for path in ["/v1/vectors/1", "/ready"] {
            let response = call(&router, "GET", path, "").await;
            assert!(response.0.is_success(), "{path}: {:?}", response.2);
        }
        assert_eq!(gets.load(Ordering::SeqCst), before + 2, "{group}");
    }
}

/// DD-009 S3 (b2), coordinator decision 12a: through the real middleware, a
/// disposable writer admits `POST /v1/admin/cloud-backup/run` before its
/// first baseline and with its budget exhausted (this router has no cloud
/// runtime, so its handler answers `admin_directory_disabled`), while data,
/// `/ready` and the archive control routes beside it stay refused and only
/// the exact receipt opens the latch. Once a transfer fences the writer the
/// trigger is refused before its handler.
#[tokio::test]
async fn disposable_router_admits_only_the_archive_trigger() {
    use super::writer_fence::admission::{
        Budget,
        tests::{disposable_fence, receipt},
    };
    const RUN: &str = "/v1/admin/cloud-backup/run";
    const SET: &str = "/v1/admin/cloud-backup/sets/20250101T000000Z-0123456789abcdef";
    #[track_caller]
    fn admitted(response: &(StatusCode, HeaderMap, Value)) {
        assert_eq!(
            (response.0, response.2["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("admin_directory_disabled")),
            "{:?}",
            response.2
        );
    }
    let controls = [
        ("POST", "/v1/admin/cloud-backup/collect".to_owned(), ""),
        ("PUT", "/v1/admin/cloud-backup".to_owned(), "{}"),
        ("POST", format!("{SET}/drill"), ""),
        ("POST", format!("{SET}/restore"), ""),
        ("POST", format!("{SET}/pins"), r#"{"reason":"r"}"#),
        ("PUT", "/v1/vectors/1".to_owned(), r#"{"vector":[1.0]}"#),
    ];
    for (budget, exhausted) in [
        (
            Budget {
                commits: 8,
                bytes: 1 << 20,
            },
            false,
        ),
        (
            Budget {
                commits: 0,
                bytes: 0,
            },
            true,
        ),
    ] {
        let memory = Arc::new(Memory::default());
        let (store, claim, fence) = disposable_fence(&memory, budget, 9);
        let service = writer(fence.clone(), false);
        let router = router(service.clone());
        for _ in 0..2 {
            admitted(&call(&router, "POST", RUN, "").await);
            for (method, path, body) in &controls {
                error(
                    &call(&router, method, path, body).await,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_archive_not_ready",
                );
            }
            for path in ["/v1/database", "/ready"] {
                error(
                    &call(&router, "GET", path, "").await,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_archive_not_ready",
                );
            }
        }
        let sequence = service.database.read().unwrap().as_ref().unwrap().sequence;
        fence.begin_ledger(sequence).unwrap();
        let cut = fence.cut_snapshot(sequence).unwrap();
        fence
            .confirm_snapshot(&cut, &receipt(&store, &claim, cut.sequence(), 1))
            .unwrap();
        admitted(&call(&router, "POST", RUN, "").await);
        let database = call(&router, "GET", "/v1/database", "").await;
        assert!(database.0.is_success(), "{:?}", database.2);
        if exhausted {
            for (method, path, body) in &controls {
                error(
                    &call(&router, method, path, body).await,
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_unarchived_budget_exceeded",
                );
            }
            error(
                &call(&router, "GET", "/ready", "").await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_unarchived_budget_exceeded",
            );
        } else {
            for (method, path, body) in [
                ("PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#),
                ("GET", "/ready", ""),
            ] {
                let response = call(&router, method, path, body).await;
                assert!(response.0.is_success(), "{path}: {:?}", response.2);
            }
        }
        let current = store.read().unwrap();
        store
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        assert!(fence.verify_before_commit().is_err());
        assert_eq!(fence.state(), FenceState::Fenced);
        error(
            &call(&router, "POST", RUN, "").await,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
    }
}

// ------------------------------------------- DD-009 S3 (c) engine meter

use super::writer_fence::admission::{
    Budget,
    tests::{disposable_fence, receipt},
};

/// A disposable writer service, grouped or not, with the engine meter
/// installed on its database (`WriterFence::install_meter`). Its data
/// latch is still closed.
struct Metered {
    store: AuthorityStore,
    claim: super::authority::Claim,
    fence: WriterFence,
    service: Service,
    router: Router,
}

impl Metered {
    fn new(budget: Budget, group: bool) -> Self {
        let memory = Arc::new(Memory::default());
        let (store, claim, fence) = disposable_fence(&memory, budget, 9);
        let service = writer(fence.clone(), group);
        {
            let mut owner = service.database.write().unwrap();
            fence.install_meter(owner.as_mut().unwrap()).unwrap();
        }
        let router = router(service.clone());
        Self {
            store,
            claim,
            fence,
            service,
            router,
        }
    }

    fn sequence(&self) -> u64 {
        self.service
            .database
            .read()
            .unwrap()
            .as_ref()
            .unwrap()
            .sequence
    }

    /// This attempt's exact receipt for a cut at the current sequence.
    fn confirm(&self, set: u64) {
        let sequence = self.sequence();
        let cut = self.fence.cut_snapshot(sequence).unwrap();
        self.fence
            .confirm_snapshot(&cut, &receipt(&self.store, &self.claim, sequence, set))
            .unwrap();
    }
}

/// DD-009 S3 (c), D-S8-2, through the real router with the engine meter
/// installed: the write that exhausts the budget keeps its success, the
/// next one is refused before its handler and nothing more commits,
/// grouped or not. Only the next confirmed cut releases the budget.
#[tokio::test]
async fn disposable_router_last_admitted_write_keeps_its_success() {
    for group in [false, true] {
        let m = Metered::new(
            Budget {
                commits: 1,
                bytes: 1 << 20,
            },
            group,
        );
        m.confirm(1);
        let c0 = m.sequence();
        let response = call(&m.router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
        assert!(response.0.is_success(), "{group}: {:?}", response.2);
        assert_eq!(m.sequence(), c0 + 1, "{group}");
        for _ in 0..2 {
            error(
                &call(&m.router, "PUT", "/v1/vectors/2", r#"{"vector":[2.0]}"#).await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_unarchived_budget_exceeded",
            );
        }
        let read = call(&m.router, "GET", "/v1/vectors/1", "").await;
        assert!(read.0.is_success(), "{group}: {:?}", read.2);
        assert_eq!(m.sequence(), c0 + 1, "{group}");
        m.confirm(2);
        let response = call(&m.router, "PUT", "/v1/vectors/2", r#"{"vector":[2.0]}"#).await;
        assert!(response.0.is_success(), "{group}: {:?}", response.2);
        assert_eq!(m.sequence(), c0 + 2, "{group}");
    }
}

/// DD-009 S3 (c), coordinator decision 9 condition 1, through the real
/// router with the engine meter installed: before this attempt's first
/// baseline every tenant-data route class is refused before its handler
/// (vectors, batches, collections, key-value, imports, graphs, search,
/// admin backups and restores, compaction, maintenance, webhooks and the
/// archive set listing) and nothing commits. With the budget exhausted
/// after the baseline every writing class is still refused while reads
/// pass the fence. A regression guard: the (b) middleware already gates
/// every route, and the meter is the engine backstop (`meter_tests`).
#[tokio::test]
async fn disposable_router_refuses_every_data_class_before_its_baseline() {
    const WRITES: &[(&str, &str, &str)] = &[
        ("PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#),
        ("DELETE", "/v1/vectors/1", ""),
        ("POST", "/v1/batches", r#"{"operations":[]}"#),
        ("POST", "/v1/collections", r#"{"name":"c","dimensions":1}"#),
        ("DELETE", "/v1/collections/c", ""),
        ("POST", "/v1/collections/default/kv/batch", "{}"),
        ("POST", "/v1/collections/default/imports", "{}"),
        ("PUT", "/v1/imports/1/chunks/0", "{}"),
        ("POST", "/v1/imports/1/finish", "{}"),
        ("POST", "/v1/graphs", r#"{"name":"g"}"#),
        ("POST", "/v1/graphs/g/batch", "{}"),
        ("POST", "/v1/admin/backups", "{}"),
        ("POST", "/v1/admin/backups/schedule/run", ""),
        ("POST", "/v1/admin/restores", "{}"),
        ("POST", "/v1/admin/restores/select", "{}"),
        ("POST", "/v1/admin/compaction/jobs", "{}"),
        ("PUT", "/v1/admin/maintenance/auto", "{}"),
        ("POST", "/v1/admin/maintenance/auto/tick", ""),
        ("POST", "/v1/index/hnsw/maintenance/tick", ""),
        ("POST", "/v1/admin/webhooks", "{}"),
    ];
    const READS: &[(&str, &str, &str)] = &[
        ("GET", "/v1/vectors/1", ""),
        ("POST", "/v1/search", r#"{"vector":[1.0],"k":1}"#),
        ("GET", "/v1/database", ""),
        ("GET", "/v1/collections", ""),
        ("GET", "/v1/collections/default/kv/entries", ""),
        ("GET", "/v1/imports/1", ""),
        ("GET", "/v1/graphs", ""),
        ("GET", "/v1/admin/backups", ""),
        ("GET", "/v1/admin/compaction", ""),
        ("GET", "/v1/admin/maintenance/auto", ""),
        ("GET", "/v1/admin/webhooks", ""),
        ("GET", "/v1/admin/cloud-backup/sets", ""),
    ];
    const LATCH: [&str; 3] = [
        "writer_archive_not_ready",
        "writer_archive_position_unknown",
        "writer_unarchived_budget_exceeded",
    ];
    for group in [false, true] {
        let m = Metered::new(
            Budget {
                commits: 0,
                bytes: 0,
            },
            group,
        );
        let c0 = m.sequence();
        for (method, path, body) in WRITES.iter().chain(READS) {
            error(
                &call(&m.router, method, path, body).await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
        }
        m.confirm(1);
        for (method, path, body) in WRITES {
            error(
                &call(&m.router, method, path, body).await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_unarchived_budget_exceeded",
            );
        }
        for (method, path, body) in READS {
            let response = call(&m.router, method, path, body).await;
            let code = response.2["error"]["code"].as_str();
            assert!(
                !code.is_some_and(|code| LATCH.contains(&code)),
                "{method} {path}: {:?}",
                response.2
            );
        }
        assert_eq!(m.sequence(), c0, "{group}");
    }
}

/// DD-009 S3 (c), coordinator decision 12c, through the real middleware: a
/// disposable writer admits `GET /v1/admin/cloud-backup`, the archive status
/// view (this router has no cloud runtime, so its handler answers
/// `admin_directory_disabled`), before its first baseline and with its
/// budget exhausted. The set listing, restores, data and `/ready` stay
/// refused until the exact receipt. Once a transfer fences the writer the
/// view is refused as any read.
#[tokio::test]
async fn disposable_router_admits_the_archive_status_view() {
    const STATUS: &str = "/v1/admin/cloud-backup";
    const SET: &str = "/v1/admin/cloud-backup/sets/20250101T000000Z-0123456789abcdef";
    #[track_caller]
    fn admitted(response: &(StatusCode, HeaderMap, Value)) {
        assert_eq!(
            (response.0, response.2["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("admin_directory_disabled")),
            "{:?}",
            response.2
        );
    }
    let reads = [
        format!("{STATUS}/sets"),
        "/v1/vectors/1".to_owned(),
        "/v1/database".to_owned(),
        "/ready".to_owned(),
    ];
    let writes = [
        ("POST", format!("{SET}/restore"), ""),
        ("POST", "/v1/admin/restores".to_owned(), "{}"),
        ("PUT", "/v1/vectors/1".to_owned(), r#"{"vector":[1.0]}"#),
    ];
    let m = Metered::new(
        Budget {
            commits: 0,
            bytes: 0,
        },
        false,
    );
    for _ in 0..2 {
        admitted(&call(&m.router, "GET", STATUS, "").await);
        for path in &reads {
            error(
                &call(&m.router, "GET", path, "").await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
        }
        for (method, path, body) in &writes {
            error(
                &call(&m.router, method, path, body).await,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
        }
    }
    m.confirm(1);
    admitted(&call(&m.router, "GET", STATUS, "").await);
    admitted(&call(&m.router, "GET", &format!("{STATUS}/sets"), "").await);
    for (method, path, body) in &writes {
        error(
            &call(&m.router, method, path, body).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_unarchived_budget_exceeded",
        );
    }
    let current = m.store.read().unwrap();
    m.store
        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
        .unwrap();
    assert!(m.fence.verify_before_commit().is_err());
    assert_eq!(m.fence.state(), FenceState::Fenced);
    error(
        &call(&m.router, "GET", STATUS, "").await,
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_authority_unavailable",
    );
}

// ------------------------------------------------ DD-009 S3 CR-S3-4

/// DD-009 S3 CR-S3-4 part 1, D-S8-2, through the real router: writes that
/// passed request admission together and then queue behind the held owner
/// lock, grouped or not, reach the engine meter. In a race for a budget
/// with room for one frame, exactly that frame commits; once the position
/// becomes unknown while they queue, none does. Every refused write answers
/// the meter's own 503 code, never 500, and appends nothing.
#[tokio::test]
async fn disposable_router_answers_a_queued_meter_refusal_with_its_code() {
    const WRITES: u64 = 3;
    for (unknown, code, committed) in [
        (false, "writer_unarchived_budget_exceeded", 1),
        (true, "writer_archive_position_unknown", 0),
    ] {
        for group in [false, true] {
            let m = Metered::new(
                Budget {
                    commits: 1,
                    bytes: 1 << 20,
                },
                group,
            );
            m.confirm(1);
            let c0 = m.sequence();
            let (held, holding) = std::sync::mpsc::channel();
            let (release, released) = std::sync::mpsc::channel::<()>();
            let database = m.service.database.clone();
            let holder = std::thread::spawn(move || {
                let _owner = database.write().unwrap();
                held.send(()).unwrap();
                released.recv().unwrap();
            });
            holding.recv().unwrap();
            let writes: Vec<_> = (1..=WRITES)
                .map(|id| {
                    let router = m.router.clone();
                    tokio::spawn(async move {
                        let path = format!("/v1/vectors/{id}");
                        call(&router, "PUT", &path, r#"{"vector":[1.0]}"#).await
                    })
                })
                .collect();
            tokio::time::timeout(std::time::Duration::from_secs(30), async {
                while m.service.workers.available_permits() != MAX_IN_FLIGHT - WRITES as usize {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("every write queues behind the held owner lock");
            if unknown {
                m.fence.mark_archive_unknown("test_unknown_while_queued");
            }
            release.send(()).unwrap();
            holder.join().unwrap();
            let mut admitted = 0;
            for write in writes {
                let response = write.await.unwrap();
                if response.0.is_success() {
                    admitted += 1;
                } else {
                    error(&response, StatusCode::SERVICE_UNAVAILABLE, code);
                }
            }
            assert_eq!(
                (admitted, m.sequence()),
                (committed, c0 + committed),
                "{group}"
            );
        }
    }
}

/// DD-009 S3 CR-S3-4 part 2: a disposable writer starts no successor
/// generation. Its commit meter is bound to the database it was installed
/// on, so a successor would commit frames its ledger never sees. The
/// refusal leaves the original handle's meter and archived position as
/// they were; a plain writer's successor still shares its fence
/// (`successor_shares_the_latched_fence`).
#[tokio::test]
async fn disposable_writer_refuses_a_successor_generation() {
    let m = Metered::new(
        Budget {
            commits: 1,
            bytes: 1 << 20,
        },
        false,
    );
    m.confirm(1);
    let c0 = m.sequence();
    let refused = m
        .service
        .successor(Database::create_in_memory(1, crate::CreateOptions::default()).unwrap());
    let message = refused
        .err()
        .expect("a disposable writer started a successor generation")
        .to_string();
    assert!(message.contains("disposable"), "{message}");
    m.fence.admit_mutation().unwrap();
    let response = call(&m.router, "PUT", "/v1/vectors/1", r#"{"vector":[1.0]}"#).await;
    assert!(response.0.is_success(), "{:?}", response.2);
    {
        let mut owner = m.service.database.write().unwrap();
        let direct = owner.as_mut().unwrap().put(2, &[2.0], b"direct");
        assert_eq!(
            crate::commit_refusal(&direct.unwrap_err()),
            Some(crate::CommitRefusal::UnarchivedBudgetExceeded)
        );
    }
    assert_eq!(m.sequence(), c0 + 1);
}
