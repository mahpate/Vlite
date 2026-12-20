//! REST freshness admission and response metadata for archive-following readers.

use std::{
    future::Future,
    sync::{Arc, OnceLock},
};

use axum::{
    http::{HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use serde_json::{Value, json};

use super::{
    ApiError, ServeMode, Service, cloud_backup,
    reader_apply::{Freshness, Observation, PinnedSet, Progress},
};

pub(super) const CHALLENGE: &str = "x-vlite-reader-challenge";
pub(super) const OBSERVATION: &str = "x-vlite-reader-observation";

pub(super) fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

/// Correlate a private probe with an independently observed replica and
/// pin, without returning deployment identifiers. This is not a signature.
pub(super) fn probe_digest(
    challenge: &str,
    revision: &str,
    replica: &str,
    pinned: PinnedSet,
    bound_ms: u64,
    headers: &HeaderMap,
) -> Option<String> {
    if !cloud_backup::is_sha256(challenge) || bound_ms == 0 {
        return None;
    }
    let fields = (
        "vlite.reader-observation/1",
        challenge,
        revision,
        replica,
        pinned,
        bound_ms,
        single(headers, "x-vlite-lineage")?,
        single(headers, "x-vlite-binding-generation")?,
        single(headers, "x-vlite-epoch")?,
        single(headers, "x-vlite-applied-sequence")?,
        single(headers, "x-vlite-applied-age-ms")?,
    );
    Some(cloud_backup::sha_hex(&serde_json::to_vec(&fields).ok()?))
}

pub(super) fn answer_probe(
    progress: &Progress,
    observed: Observation,
    challenge: &str,
    response: &mut Response,
) {
    if response.status() == StatusCode::OK
        && progress.failure().is_none()
        && let Some((revision, replica)) = &progress.serving_replica
        && let Some(pinned) = observed.pinned
        && let Some(digest) = probe_digest(
            challenge,
            revision,
            replica,
            pinned,
            progress.bound(),
            response.headers(),
        )
    {
        response.headers_mut().insert(
            OBSERVATION,
            HeaderValue::from_str(&digest).expect("hex observation"),
        );
        response
            .headers_mut()
            .insert("cache-control", HeaderValue::from_static("no-store"));
    }
}

tokio::task_local! {
    static READ: Arc<OnceLock<Option<Observation>>>;
}

/// The reader observation a request's first protected database access was
/// made under (GATE-004). A swap publishes its confirmation under the
/// database write lock, so the observation noted under the owner lock
/// belongs to the generation that access read; a confirmation published
/// after it is never borrowed.
#[derive(Default)]
pub(super) struct ReadPoint(Arc<OnceLock<Option<Observation>>>);

impl ReadPoint {
    pub(super) fn scope<F: Future>(&self, handling: F) -> impl Future<Output = F::Output> {
        READ.scope(self.0.clone(), handling)
    }

    /// The noted observation; `None` when the request read no database.
    pub(super) fn observed(&self) -> Option<Option<Observation>> {
        self.0.get().copied()
    }
}

/// Captures the current request's [`ReadPoint`] before a database access
/// moves to a blocking worker. Call the result with the owner lock held;
/// it does nothing outside a request or without a followed archive.
pub(super) fn note_read(
    service: &Service,
) -> impl FnOnce() -> Result<(), ApiError> + Send + 'static {
    let point = service
        .reader
        .clone()
        .and_then(|progress| READ.try_with(|slot| (slot.clone(), progress)).ok());
    move || {
        if let Some((slot, progress)) = point {
            let current = progress.observation();
            let first = *slot.get_or_init(|| current);
            // A handler with multiple accesses cannot report one point for
            // two different positions. A renewal alone leaves the point intact.
            if first.map(Observation::position) != current.map(Observation::position) {
                return Err(stale());
            }
        }
        Ok(())
    }
}

impl Service {
    /// Whether a bounded reader is past its staleness bound. Freshness ages
    /// on the reader's local monotonic clock; the wall time a caller passes
    /// is not consulted, so a stepped wall clock never renews freshness.
    pub(super) fn reader_stale(&self, _now: u64) -> bool {
        self.reader_freshness()
            .is_some_and(|freshness| freshness.stale)
    }

    /// The freshness of a reader's last confirmation, `None` when this
    /// service does not follow an archive.
    fn reader_freshness(&self) -> Option<Freshness> {
        if self.serve.mode != ServeMode::Reader {
            return None;
        }
        let progress = self.reader.as_ref()?;
        Some(progress.freshness(progress.observation()))
    }
}

pub(super) fn stale() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "reader_stale",
        "this reader has not confirmed fresh data within its staleness bound; send reads to the writer",
    )
}

pub(super) fn report(service: &Service, hide: bool, _now: u64) -> Option<Value> {
    service.reader.as_ref().map(|progress| {
        let observed = READ
            .try_with(|slot| *slot.get_or_init(|| progress.observation()))
            .unwrap_or_else(|_| progress.observation());
        let freshness = progress.freshness(observed);
        json!({
            "applied_sequence": if hide { None } else { Some(freshness.sequence) },
            "age_ms": freshness.age_ms,
            "bound_ms": progress.bound(),
            "stale": service.serve.mode == ServeMode::Reader && freshness.stale,
            "failed": progress.failure().is_some(),
        })
    })
}

/// Stamp authenticated replies with the same age used for the final decision.
pub(super) fn headers(service: &Service, freshness: Freshness, response: &mut Response) {
    let values = [
        (
            "x-vlite-lineage",
            service.lineage.map(|lineage| format!("{lineage:016x}")),
        ),
        (
            "x-vlite-binding-generation",
            Some(service.binding_generation().to_string()),
        ),
        (
            "x-vlite-applied-age-ms",
            freshness.age_ms.map(|age| age.to_string()),
        ),
        (
            "x-vlite-applied-sequence",
            (!service.metrics_blocked_by_memory()).then(|| freshness.sequence.to_string()),
        ),
        (
            "x-vlite-epoch",
            freshness.epoch.map(|epoch| epoch.to_string()),
        ),
    ];
    for (name, value) in values {
        if let Some(value) = value {
            response.headers_mut().insert(
                name,
                HeaderValue::from_str(&value).expect("numeric reader response header"),
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
        response::Response,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::{
        Database,
        server::{
            BearerToken, ServeMode, Service, authenticated_router, reader_apply::Progress,
            reserved, router,
        },
    };

    fn reader() -> (tempfile::TempDir, Service, Arc<Progress>) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader.vlite");
        let mut db = Database::create(&path, 1).unwrap();
        db.put(1, &[1.0], b"").unwrap();
        db.close().unwrap();
        let mut service = Service::new(Database::open_read_only(&path).unwrap())
            .with_serve_mode(ServeMode::Reader)
            .unwrap();
        let progress = Arc::new(Progress::manual(1_000));
        service.reader = Some(progress.clone());
        (dir, service, progress)
    }

    /// Publishes a confirmation of `sequence` at `epoch` read at the
    /// current (manual) clock.
    fn confirm(progress: &Progress, sequence: u64, epoch: Option<u64>) {
        let anchor = progress.sample().unwrap();
        assert!(progress.publish(sequence, epoch, anchor, 0));
    }

    fn tagged(response: &Response) -> bool {
        response
            .headers()
            .keys()
            .any(|key| key.as_str().starts_with("x-vlite-"))
    }

    #[tokio::test]
    async fn readiness_reads_status_and_headers_share_one_local_age() {
        let (_dir, service, progress) = reader();
        progress.set_bound(30_000);
        confirm(&progress, 7, Some(5));
        // age == bound is fresh on every path.
        progress.set_clock_ms(31_000);
        for uri in ["/ready", "/v1/vectors/1"] {
            let response = request(&service, uri).await;
            assert_eq!(response.status(), StatusCode::OK, "{uri}");
            assert_eq!(response.headers()["x-vlite-applied-age-ms"], "30000");
        }
        let status = body(request(&service, "/v1/admin/serve-status").await).await;
        assert_eq!(status["reader"]["age_ms"], 30_000);
        assert_eq!(status["reader"]["stale"], false);
        // One nanosecond past the bound rounds up and is stale everywhere.
        progress.set_clock(
            std::time::Duration::from_millis(31_000) + std::time::Duration::from_nanos(1),
        );
        for uri in ["/ready", "/v1/vectors/1"] {
            let response = request(&service, uri).await;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
            assert_eq!(response.headers()["x-vlite-applied-age-ms"], "30001");
            assert_eq!(body(response).await["error"]["code"], "reader_stale");
        }
        let status = body(request(&service, "/v1/admin/serve-status").await).await;
        assert_eq!(status["reader"]["age_ms"], 30_001);
        assert_eq!(status["reader"]["stale"], true);
        // A clock below the confirmation is refused, never age zero.
        progress.set_clock_ms(999);
        for uri in ["/ready", "/v1/vectors/1"] {
            let response = request(&service, uri).await;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
            assert!(!response.headers().contains_key("x-vlite-applied-age-ms"));
            assert_eq!(body(response).await["error"]["code"], "reader_stale");
        }
        let status = body(request(&service, "/v1/admin/serve-status").await).await;
        assert!(status["reader"]["age_ms"].is_null());
        assert_eq!(status["reader"]["stale"], true);
        assert_eq!(status["reader"]["applied_sequence"], 7);
    }

    #[tokio::test]
    async fn expiry_during_a_read_refuses_the_original_result_even_after_a_new_confirmation() {
        use axum::routing::get;
        for (path, status) in [
            ("/ready", StatusCode::OK),
            ("/v1/vectors/1", StatusCode::OK),
            ("/v1/vectors/2", StatusCode::NOT_FOUND),
            ("/v1/vectors/3", StatusCode::NOT_MODIFIED),
        ] {
            let (_dir, service, progress) = reader();
            progress.set_bound(10_000);
            confirm(&progress, 2, Some(1));
            progress.set_clock_ms(11_000);
            let advancing = progress.clone();
            let app = axum::Router::new()
                .route(
                    path,
                    get(move || async move {
                        advancing.set_clock_ms(11_001);
                        confirm(&advancing, 3, Some(2));
                        (status, [("etag", "\"old\"")], "expired result")
                    }),
                )
                .layer(axum::middleware::from_fn_with_state(
                    service,
                    crate::server::observe,
                ));
            let response = app
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{path}");
            let headers = response.headers();
            assert_eq!(headers["x-vlite-applied-age-ms"], "10001");
            assert_eq!(headers["x-vlite-applied-sequence"], "2");
            assert_eq!(headers["x-vlite-epoch"], "1");
            assert_eq!(headers["cache-control"], "no-store");
            assert!(headers.contains_key("x-request-id"));
            assert!(!headers.contains_key("etag"));
            assert_eq!(body(response).await["error"]["code"], "reader_stale");
            assert_eq!(progress.applied().0, 3);
        }
    }

    #[tokio::test]
    async fn headers_never_pair_a_response_with_a_newer_observation() {
        use axum::routing::get;
        let (_dir, service, progress) = reader();
        confirm(&progress, 7, Some(5));
        let swapping = progress.clone();
        // The handler produced its answer from the generation confirmed at
        // 7/epoch 5; a swap then publishes 9/epoch 6 before it returns.
        let app = axum::Router::new()
            .route(
                "/probe",
                get(move || async move {
                    swapping.set_clock_ms(2_000);
                    confirm(&swapping, 9, Some(6));
                    StatusCode::OK
                }),
            )
            .layer(axum::middleware::from_fn_with_state(
                service,
                crate::server::observe,
            ));
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/probe")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let headers = response.headers();
        assert_eq!(headers["x-vlite-applied-sequence"], "7");
        assert_eq!(headers["x-vlite-epoch"], "5");
        assert_eq!(headers["x-vlite-applied-age-ms"], "1000");
        assert_eq!(progress.applied().0, 9);
        assert_eq!(progress.epoch(), Some(6));
    }

    /// GATE-004: a request is stamped with the observation its first
    /// protected read was made under, not the one at dispatch nor one
    /// published after that read (even one a later read sees), and it still
    /// ages to completion: an expired 200, 404 or 304 is refused.
    #[tokio::test]
    async fn a_request_keeps_the_observation_of_its_first_read() {
        use axum::routing::get;
        for status in [
            StatusCode::OK,
            StatusCode::NOT_FOUND,
            StatusCode::NOT_MODIFIED,
        ] {
            let (_dir, service, progress) = reader();
            progress.set_bound(10_000);
            confirm(&progress, 2, Some(1));
            let (reading, advancing) = (service.clone(), progress.clone());
            let app = axum::Router::new()
                .route(
                    "/probe",
                    get(move || {
                        let (reading, advancing) = (reading.clone(), advancing.clone());
                        async move {
                            // Confirmed after dispatch, before the read.
                            advancing.set_clock_ms(2_000);
                            confirm(&advancing, 3, Some(2));
                            reading.run_read(|_| Ok(())).await.unwrap();
                            // Reconfirmation at the same position must not extend the read.
                            advancing.set_clock_ms(3_000);
                            confirm(&advancing, 3, Some(2));
                            reading.run_read(|_| Ok(())).await.unwrap();
                            advancing.set_clock_ms(12_001);
                            (status, [("etag", "\"old\"")], "expired result")
                        }
                    }),
                )
                .layer(axum::middleware::from_fn_with_state(
                    service,
                    crate::server::observe,
                ));
            let response = app
                .oneshot(
                    Request::builder()
                        .uri("/probe")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::SERVICE_UNAVAILABLE,
                "{status}"
            );
            let headers = response.headers();
            assert_eq!(headers["x-vlite-applied-sequence"], "3", "{status}");
            assert_eq!(headers["x-vlite-epoch"], "2", "{status}");
            assert_eq!(headers["x-vlite-applied-age-ms"], "10001", "{status}");
            assert!(!headers.contains_key("etag"));
            assert_eq!(body(response).await["error"]["code"], "reader_stale");
            assert_eq!(progress.applied().0, 3);
        }
    }

    #[tokio::test]
    async fn a_second_read_cannot_mix_positions_or_change_the_status_stamp() {
        for (sequence, epoch) in [(8, 5), (7, 6)] {
            let (_dir, service, progress) = reader();
            progress.set_bound(10_000);
            confirm(&progress, 7, Some(5));
            let point = super::ReadPoint::default();
            point
                .scope(async {
                    service.run_read(|_| Ok(())).await.unwrap();
                    progress.set_clock_ms(2_000);
                    confirm(&progress, sequence, Some(epoch));
                    let result = service.run_read(|_| Ok(())).await;
                    assert_eq!(result.unwrap_err().code, "reader_stale");
                    let status = super::report(&service, false, 2_000).unwrap();
                    assert_eq!(status["applied_sequence"], 7);
                    assert_eq!(status["age_ms"], 1_000);
                })
                .await;
        }
    }

    #[tokio::test]
    async fn stale_or_rejected_callers_get_no_reader_metadata() {
        const TOKEN: &str = "reader_token_reader_token_reader_tok_1";
        let (_dir, service, progress) = reader();
        progress.set_bound(30_000);
        confirm(&progress, 7, Some(5));
        progress.set_clock_ms(40_000);
        let app = authenticated_router(service, BearerToken::new(TOKEN).unwrap());
        for (uri, token, status) in [
            ("/v1/vectors/1", None, StatusCode::UNAUTHORIZED),
            ("/v1/vectors/1", Some("wrong"), StatusCode::UNAUTHORIZED),
            ("/v1/admin/serve-status", None, StatusCode::UNAUTHORIZED),
            (
                "/v1/vectors/1",
                Some(TOKEN),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
        ] {
            let mut request = Request::builder().uri(uri);
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri} {token:?}");
            assert_eq!(tagged(&response), token == Some(TOKEN), "{uri} {token:?}");
            let text = body(response).await.to_string();
            assert!(!text.contains("applied_sequence"), "{uri} {token:?}");
        }
    }

    async fn request(service: &Service, uri: &str) -> Response {
        router(service.clone())
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn body(response: Response) -> Value {
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn stale_reader_refuses_readiness_and_reads_but_reports_status() {
        let (_dir, service, progress) = reader();
        progress.set_bound(60_000);
        confirm(&progress, 7, None);
        for uri in ["/ready", "/v1/vectors/1"] {
            assert_eq!(request(&service, uri).await.status(), StatusCode::OK);
        }
        progress.set_clock_ms(121_000);
        for uri in ["/ready", "/v1/vectors/1"] {
            let response = request(&service, uri).await;
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(body(response).await["error"]["code"], "reader_stale");
        }
        let response = request(&service, "/v1/admin/serve-status").await;
        assert_eq!(response.status(), StatusCode::OK);
        let status = body(response).await;
        assert_eq!(status["binding_generation"], 0);
        assert_eq!(status["reader"]["applied_sequence"], 7);
        assert_eq!(status["reader"]["age_ms"], 120_000);
        assert_eq!(status["reader"]["bound_ms"], 60_000);
        assert_eq!(status["reader"]["stale"], true);
        assert_eq!(status["reader"]["failed"], false);
        assert!(status["epoch"].is_null());
        progress.fail("position 999 cannot be applied".into());
        let status = body(request(&service, "/v1/admin/serve-status").await).await;
        assert_eq!(status["reader"]["failed"], true);
        // The failure text can name a log position, so it must not leak.
        // Match its words, not "999": the random hex lineage in the same
        // report contains "999" in about 0.3% of runs.
        assert!(
            !status.to_string().contains("cannot be applied"),
            "{status}"
        );
        let response = request(&service, "/ready").await;
        assert_eq!(body(response).await["error"]["code"], "reader_apply_failed");
    }

    #[tokio::test]
    async fn unconfirmed_reader_needs_a_bound_and_equality_is_fresh() {
        let (_dir, service, progress) = reader();
        assert!(!service.reader_stale(10_000));
        assert_eq!(request(&service, "/ready").await.status(), StatusCode::OK);
        let response = request(&service, "/ready").await;
        assert!(!response.headers().contains_key("x-vlite-applied-age-ms"));
        progress.set_bound(100);
        assert!(service.reader_stale(10_000));
        for uri in ["/ready", "/v1/vectors/1"] {
            assert_eq!(
                request(&service, uri).await.status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        confirm(&progress, 1, None);
        progress.set_clock_ms(1_100);
        assert!(!service.reader_stale(0));
        progress.set_clock_ms(1_101);
        assert!(service.reader_stale(0));
        progress.set_bound(0);
        assert!(!service.reader_stale(u64::MAX));
        assert_eq!(
            request(&service, "/v1/vectors/1").await.status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn reader_headers_cover_success_and_errors_and_hide_memory_positions() {
        let (_dir, mut service, progress) = reader();
        confirm(&progress, 7, None);
        for uri in ["/v1/vectors/1", "/v1/vectors/99", "/health"] {
            let response = request(&service, uri).await;
            let headers = response.headers();
            assert_eq!(
                headers["x-vlite-lineage"],
                format!("{:016x}", service.lineage.unwrap())
            );
            assert_eq!(headers["x-vlite-binding-generation"], "0");
            assert_eq!(headers["x-vlite-applied-sequence"], "7");
            assert!(
                headers["x-vlite-applied-age-ms"]
                    .to_str()
                    .unwrap()
                    .parse::<u64>()
                    .is_ok()
            );
        }
        let set = crate::memory::binding::parse(
            &serde_json::to_vec(&json!({
                "version": "memory-bindings-v1",
                "bindings": [{
                    "binding": "memory", "tenant": "@root", "generation": 1,
                    "state": "active", "graph": "memory_graph", "receipt_window_ms": 1,
                    "evidence_collection": null, "schema_version": "memory-schema-v1",
                    "ranking_version": "memory-ranking-v1", "digest_version": "memory-request-v1",
                    "grants": []
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        service.memory_bindings = Arc::new(reserved::Served::new(
            Arc::new(reserved::Bindings::new(set)),
            None,
        ));
        let response = request(&service, "/v1/admin/serve-status").await;
        assert!(!response.headers().contains_key("x-vlite-applied-sequence"));
        assert_eq!(
            response.headers()["x-vlite-binding-generation"],
            service.binding_generation().to_string()
        );
        let status = body(response).await;
        assert!(status["reader"]["applied_sequence"].is_null());
        assert!(status["reader"]["age_ms"].is_u64());
        service.lineage = None;
        let response = request(&service, "/health").await;
        assert!(!response.headers().contains_key("x-vlite-lineage"));
    }

    #[tokio::test]
    async fn reader_stamps_its_followed_epoch_only_once_known() {
        let (_dir, service, progress) = reader();
        confirm(&progress, 7, None);
        let response = request(&service, "/v1/vectors/1").await;
        assert!(!response.headers().contains_key("x-vlite-epoch"));
        confirm(&progress, 7, Some(5));
        for uri in ["/v1/vectors/1", "/v1/vectors/99", "/health"] {
            let response = request(&service, uri).await;
            assert_eq!(
                response
                    .headers()
                    .get_all("x-vlite-epoch")
                    .iter()
                    .collect::<Vec<_>>(),
                ["5"],
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn reader_headers_go_only_to_authenticated_callers() {
        const TOKEN: &str = "reader_token_reader_token_reader_tok_1";
        let (_dir, service, progress) = reader();
        confirm(&progress, 7, Some(5));
        let app = authenticated_router(service, BearerToken::new(TOKEN).unwrap());
        for (uri, token, status) in [
            ("/health", None, StatusCode::OK),
            ("/v1/vectors/1", None, StatusCode::UNAUTHORIZED),
            ("/v1/vectors/1", Some("wrong"), StatusCode::UNAUTHORIZED),
            ("/health", Some(TOKEN), StatusCode::OK),
            ("/v1/vectors/1", Some(TOKEN), StatusCode::OK),
        ] {
            let mut request = Request::builder().uri(uri);
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri}");
            let tagged = response
                .headers()
                .keys()
                .any(|key| key.as_str().starts_with("x-vlite-"));
            assert_eq!(tagged, token == Some(TOKEN), "{uri} {token:?}");
        }
    }

    #[tokio::test]
    async fn non_followers_have_no_reader_headers_or_status_and_are_not_stale() {
        for mode in [ServeMode::Standalone, ServeMode::Writer] {
            let service = Service::new(Database::create_in_memory(1, Default::default()).unwrap())
                .with_serve_mode(mode)
                .unwrap();
            assert!(!service.reader_stale(u64::MAX));
            let response = request(&service, "/v1/admin/serve-status").await;
            assert_eq!(response.status(), StatusCode::OK);
            assert!(
                !response
                    .headers()
                    .keys()
                    .any(|key| key.as_str().starts_with("x-vlite-"))
            );
            let status = body(response).await;
            assert_eq!(status["binding_generation"], 0);
            assert!(status["reader"].is_null());
            assert_eq!(request(&service, "/ready").await.status(), StatusCode::OK);
        }
        let (_dir, mut service, _) = reader();
        service.reader = None;
        assert!(!service.reader_stale(u64::MAX));
        let response = request(&service, "/v1/admin/serve-status").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            !response
                .headers()
                .keys()
                .any(|key| key.as_str().starts_with("x-vlite-"))
        );
        let status = body(response).await;
        assert_eq!(status["binding_generation"], 0);
        assert!(status["reader"].is_null());
    }
}
