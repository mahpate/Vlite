//! HA:ITEM-044 slice 5: a test-only, non-actuating prototype of the manual
//! failover admin routes over the in-memory model and its fake port.
//!
//! It is never mounted by `server::routes`, has no production constructor,
//! reads no Azure state, writes no authority and accepts no fence evidence
//! from a caller. Its paths are deliberately outside `/v1/admin/` so that no
//! inventory mistakes them for an API. Every response carries the prototype
//! envelope and header. A fake transfer is never a failover, a fence proof
//! or a qualification; the live control host, writer fence, credential
//! boundary and recovery (slices 6 and 7) stay blocked. The shared contract
//! is `tests/fixtures/ha/failover-prototype-contract.json`.

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Bytes,
    extract::State as Extract,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};

use super::{Error, Model, OPERATION, Slot, State};

const LABEL: &str = "HA:ITEM-044 slice 5";
const ADMIN_TOKEN: &str = "prototype-admin";
const READ_ONLY_TOKEN: &str = "prototype-reader";

const REFUSALS: &[(&str, u16)] = &[
    ("admin_auth_required", 401),
    ("unauthorized", 401),
    ("read_only", 403),
    ("invalid_json", 422),
    ("invalid_arguments", 422),
    ("failover_ack_mismatch", 409),
    ("failover_report_stale", 409),
    ("failover_fence_unconfirmed", 409),
    ("failover_already_dispatched", 409),
    ("failover_not_dispatched", 409),
    ("failover_cancelled", 409),
    ("failover_already_transferred", 409),
    ("failover_conflict", 409),
    ("failover_operation_terminal", 409),
    ("failover_authority_invalid", 409),
    ("failover_target_unserialized", 409),
    ("lifecycle_reserved", 409),
    ("failover_indeterminate", 503),
    ("failover_journal_unavailable", 503),
];

const STATES: [(State, &str); 9] = [
    (State::AwaitingReport, "awaiting_report"),
    (State::ReportReady, "report_ready"),
    (State::Acknowledged, "acknowledged"),
    (State::TransferPending, "transfer_pending"),
    (State::Reconciling, "reconciling"),
    (State::Indeterminate, "indeterminate"),
    (State::TransferPrepared, "transfer_prepared"),
    (State::Conflict, "conflict"),
    (State::Cancelled, "cancelled"),
];

struct Prototype {
    model: Model,
    open_admin: bool,
    audit: Vec<Value>,
}

type Shared = Arc<Mutex<Prototype>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Caller {
    Admin,
    ReadOnly,
}

fn code(error: Error) -> &'static str {
    match error {
        Error::Acknowledgement => "failover_ack_mismatch",
        Error::Stale => "failover_report_stale",
        Error::Fence => "failover_fence_unconfirmed",
        // Unknown authority or outcome: stop and inspect, never retry.
        Error::Uncertain => "failover_indeterminate",
        Error::AlreadyDispatched => "failover_already_dispatched",
        Error::Cancelled => "failover_cancelled",
        Error::AlreadyTransferred => "failover_already_transferred",
        // This operation sealed a terminal: it is over and never reruns.
        Error::Terminal => "failover_operation_terminal",
        Error::ActuatorUnproven | Error::NotSealed => "failover_conflict",
        Error::Invalid => "failover_authority_invalid",
        Error::Reserved | Error::GuardHeld => "lifecycle_reserved",
        Error::Unserialized => "failover_target_unserialized",
        Error::NotPersisted => "failover_journal_unavailable",
    }
}

fn envelope() -> Map<String, Value> {
    let Value::Object(envelope) = json!({
        "prototype": LABEL,
        "actuating": false,
        "authority": "fake_in_memory",
        "qualified": false,
    }) else {
        unreachable!("an object literal")
    };
    envelope
}

fn respond(status: StatusCode, mut body: Map<String, Value>) -> Response {
    body.extend(envelope());
    let mut response = (status, Json(Value::Object(body))).into_response();
    response.headers_mut().insert(
        "x-vlite-prototype",
        HeaderValue::from_static("non-actuating"),
    );
    response
}

fn refusal(code: &'static str, operation: Option<Value>) -> Response {
    let status = REFUSALS
        .iter()
        .find(|(known, _)| *known == code)
        .and_then(|(_, status)| StatusCode::from_u16(*status).ok())
        .expect("every refusal code is listed");
    let mut body = Map::new();
    body.insert(
        "error".into(),
        json!({"code": code, "message": "refused by the non-actuating failover prototype"}),
    );
    if let Some(operation) = operation {
        body.insert("operation".into(), operation);
    }
    respond(status, body)
}

fn view(model: &Model) -> Value {
    let state = STATES
        .iter()
        .find(|(state, _)| *state == model.state)
        .map(|(_, name)| *name)
        .expect("every state is named");
    let report = model.report.as_ref().map(|report| {
        json!({
            "digest": report.digest,
            "generation": report.generation.to_string(),
            "epoch": report.authority.record.epoch.to_string(),
            "revision": report.authority.record.revision,
        })
    });
    let terminal = model.terminal.as_ref().map(|observed| {
        json!({
            "epoch": observed.record.epoch.to_string(),
            "phase": observed.record.phase,
            "writer_id": observed.record.writer_id,
        })
    });
    json!({
        "state": state,
        "report": report,
        "acknowledged": model.acknowledgement.is_some(),
        "may_have_dispatched": model.pending.as_ref().is_some_and(|pending| pending.may_have_dispatched),
        "terminal_on_fake_authority": terminal,
        "slot_released": matches!(model.control.slot, Some(Slot::Released { .. })),
        "replacement_started": false,
    })
}

fn caller(prototype: &Prototype, headers: &HeaderMap) -> Result<Caller, &'static str> {
    if prototype.open_admin {
        return Err("admin_auth_required");
    }
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match presented {
        Some(ADMIN_TOKEN) => Ok(Caller::Admin),
        Some(READ_ONLY_TOKEN) => Ok(Caller::ReadOnly),
        _ => Err("unauthorized"),
    }
}

/// Only the documented fields; an empty body is `{}`. Fence or authority
/// claims in a body are unknown fields and are refused.
fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, &'static str> {
    let bytes = if bytes.iter().all(u8::is_ascii_whitespace) {
        b"{}".as_slice()
    } else {
        bytes
    };
    serde_json::from_slice(bytes).map_err(|_| "invalid_json")
}

fn decimal(text: &str) -> Result<u64, &'static str> {
    if text.is_empty()
        || (text.len() > 1 && text.starts_with('0'))
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("invalid_arguments");
    }
    text.parse().map_err(|_| "invalid_arguments")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Acknowledge {
    report_digest: String,
    report_generation: String,
    epoch: String,
    revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transfer {
    report_digest: String,
}

type Step = Result<StatusCode, &'static str>;

/// Authenticates, runs one model step for an administrator and audits it.
fn act(
    shared: &Shared,
    headers: &HeaderMap,
    action: &'static str,
    step: impl FnOnce(&mut Model) -> Step,
) -> Response {
    let mut prototype = shared.lock().expect("prototype state");
    let caller = match caller(&prototype, headers) {
        Ok(caller) => caller,
        Err(code) => return refusal(code, None),
    };
    let (actor, outcome) = match caller {
        Caller::ReadOnly => ("read_only_token", Err("read_only")),
        Caller::Admin => ("admin_token", step(&mut prototype.model)),
    };
    prototype.audit.push(json!({
        "event": "failover_prototype",
        "action": action,
        "actor": actor,
        "outcome": outcome.err().unwrap_or("ok"),
    }));
    let operation = view(&prototype.model);
    match (caller, outcome) {
        (Caller::ReadOnly, _) => refusal("read_only", None),
        (_, Ok(status)) => respond(status, Map::from_iter([("operation".into(), operation)])),
        (_, Err(code)) => refusal(code, Some(operation)),
    }
}

fn dispatched(model: &Model) -> bool {
    model
        .pending
        .as_ref()
        .is_some_and(|pending| pending.may_have_dispatched)
}

async fn status(Extract(shared): Extract<Shared>, headers: HeaderMap) -> Response {
    let prototype = shared.lock().expect("prototype state");
    match caller(&prototype, &headers) {
        Ok(_) => respond(
            StatusCode::OK,
            Map::from_iter([("operation".into(), view(&prototype.model))]),
        ),
        Err(code) => refusal(code, None),
    }
}

async fn report(Extract(shared): Extract<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    act(&shared, &headers, "report", |model| {
        parse::<Empty>(&body)?;
        if model.control.check_reservation(OPERATION).is_err() {
            model.reserve().map_err(code)?;
        }
        model.publish_report("prototype report").map_err(code)?;
        Ok(StatusCode::OK)
    })
}

async fn acknowledge(
    Extract(shared): Extract<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    act(&shared, &headers, "acknowledge", |model| {
        let input: Acknowledge = parse(&body)?;
        let generation = decimal(&input.report_generation)?;
        let epoch = decimal(&input.epoch)?;
        let report = model.report.as_ref().ok_or("failover_ack_mismatch")?;
        if input.report_digest != report.digest
            || generation != report.generation
            || epoch != report.authority.record.epoch
            || input.revision != report.authority.record.revision
        {
            return Err("failover_ack_mismatch");
        }
        model.acknowledge().map_err(code)?;
        Ok(StatusCode::OK)
    })
}

async fn transfer(Extract(shared): Extract<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    act(&shared, &headers, "transfer", |model| {
        let input: Transfer = parse(&body)?;
        if dispatched(model) {
            return Err("failover_already_dispatched");
        }
        if model
            .report
            .as_ref()
            .is_none_or(|report| report.digest != input.report_digest)
        {
            return Err("failover_ack_mismatch");
        }
        model.prepare().map_err(code)?;
        model.dispatch().map_err(code)?;
        // Sent to the fake port only; its outcome is unknown until reconciled.
        Ok(StatusCode::ACCEPTED)
    })
}

async fn reconcile(Extract(shared): Extract<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    act(&shared, &headers, "reconcile", |model| {
        parse::<Empty>(&body)?;
        if model.terminal.is_none() && !dispatched(model) {
            return Err("failover_not_dispatched");
        }
        match model.reconcile().map_err(code)? {
            State::TransferPrepared => Ok(StatusCode::OK),
            State::Conflict => Err("failover_conflict"),
            _ => Err("failover_indeterminate"),
        }
    })
}

async fn cancel(Extract(shared): Extract<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    act(&shared, &headers, "cancel", |model| {
        parse::<Empty>(&body)?;
        model.cancel().map_err(code)?;
        Ok(StatusCode::OK)
    })
}

async fn release(Extract(shared): Extract<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    act(&shared, &headers, "release", |model| {
        parse::<Empty>(&body)?;
        model.seal().map_err(code)?;
        model.release().map_err(code)?;
        Ok(StatusCode::OK)
    })
}

fn router(shared: Shared) -> Router {
    Router::new()
        .route("/prototype/failover", get(status))
        .route("/prototype/failover/report", post(report))
        .route("/prototype/failover/acknowledge", post(acknowledge))
        .route("/prototype/failover/transfer", post(transfer))
        .route("/prototype/failover/reconcile", post(reconcile))
        .route("/prototype/failover/cancel", post(cancel))
        .route("/prototype/failover/release", post(release))
        .with_state(shared)
}

#[cfg(test)]
mod tests {
    use axum::{
        body::Body,
        http::{HeaderMap, Request, StatusCode, header},
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::super::{Error, Guard, Slot};
    use super::*;

    const CONTRACT: &str =
        include_str!("../../../tests/fixtures/ha/failover-prototype-contract.json");
    const ADMIN: &str = ADMIN_TOKEN;
    const READER: &str = READ_ONLY_TOKEN;

    fn contract() -> Value {
        serde_json::from_str(CONTRACT).unwrap()
    }

    fn shared() -> Shared {
        Arc::new(Mutex::new(Prototype {
            model: Model::unreserved(),
            open_admin: false,
            audit: Vec::new(),
        }))
    }

    fn routes() -> Vec<(String, String)> {
        contract()["routes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|route| {
                (
                    route[0].as_str().unwrap().to_owned(),
                    route[1].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    async fn call(
        router: &Router,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: &str,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn admin(router: &Router, path: &str, body: &str) -> (StatusCode, Value) {
        let method = if path == "/prototype/failover" {
            "GET"
        } else {
            "POST"
        };
        let (status, _, body) = call(router, method, path, Some(ADMIN), body).await;
        (status, body)
    }

    fn assert_labelled(headers: &HeaderMap, body: &Value) {
        let contract = contract();
        let name = contract["header"][0].as_str().unwrap();
        let value = contract["header"][1].as_str().unwrap();
        assert_eq!(headers[name], value);
        for (key, expected) in contract["envelope"].as_object().unwrap() {
            assert_eq!(&body[key], expected, "{key} in {body}");
        }
    }

    fn assert_refused(status: StatusCode, body: &Value, code: &str) {
        assert_eq!(body["error"]["code"], code, "{body}");
        assert_eq!(
            u64::from(status.as_u16()),
            contract()["refusals"][code].as_u64().unwrap(),
            "{code}"
        );
    }

    fn exact(report: &Value) -> Value {
        json!({
            "report_digest": report["digest"],
            "report_generation": report["generation"],
            "epoch": report["epoch"],
            "revision": report["revision"],
        })
    }

    /// Reports and acknowledges exactly what the operator was shown.
    async fn acknowledged(router: &Router) -> Value {
        let (status, body) = admin(router, "/prototype/failover/report", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let report = body["operation"]["report"].clone();
        let (status, body) = admin(
            router,
            "/prototype/failover/acknowledge",
            &exact(&report).to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["state"], "acknowledged");
        report
    }

    fn transfer_body(report: &Value) -> String {
        json!({"report_digest": report["digest"]}).to_string()
    }

    #[tokio::test]
    async fn failover_prototype_is_not_mounted_by_the_server() {
        let service = crate::server::Service::new(
            crate::Database::create_in_memory(1, crate::CreateOptions::default()).unwrap(),
        );
        let server = crate::server::router(service);
        for (method, path) in routes() {
            let (status, _, body) = call(&server, &method, &path, None, "{}").await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {body}");
        }
    }

    #[tokio::test]
    async fn failover_prototype_labels_every_response_non_actuating() {
        let state = shared();
        let router = router(state.clone());
        for (method, path) in routes() {
            for token in [None, Some(READER), Some(ADMIN)] {
                let (status, headers, body) = call(&router, &method, &path, token, "").await;
                assert_ne!(status, StatusCode::NOT_FOUND, "{method} {path}");
                assert_labelled(&headers, &body);
                if let Some(operation) = body.get("operation") {
                    assert_eq!(operation["replacement_started"], false);
                }
            }
        }
        assert_eq!(state.lock().unwrap().model.port.dispatches, 0);
    }

    #[tokio::test]
    async fn failover_prototype_refuses_open_admin_and_non_admin_callers() {
        let state = shared();
        let router = router(state.clone());
        let (status, _, body) = call(&router, "GET", "/prototype/failover", None, "").await;
        assert_refused(status, &body, "unauthorized");
        assert!(body.get("operation").is_none());
        let (status, _, body) = call(
            &router,
            "POST",
            "/prototype/failover/report",
            Some("wrong"),
            "",
        )
        .await;
        assert_refused(status, &body, "unauthorized");
        let (status, _, body) = call(&router, "GET", "/prototype/failover", Some(READER), "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["state"], "awaiting_report");
        for path in [
            "report",
            "acknowledge",
            "transfer",
            "reconcile",
            "cancel",
            "release",
        ] {
            let path = format!("/prototype/failover/{path}");
            let (status, _, body) = call(&router, "POST", &path, Some(READER), "").await;
            assert_refused(status, &body, "read_only");
            assert!(body.get("operation").is_none());
        }
        state.lock().unwrap().open_admin = true;
        for (method, path) in routes() {
            let (status, _, body) = call(&router, &method, &path, Some(ADMIN), "").await;
            assert_refused(status, &body, "admin_auth_required");
        }
        let state = state.lock().unwrap();
        assert_eq!(state.model.port.dispatches, 0);
        assert!(state.model.report.is_none());
    }

    #[tokio::test]
    async fn failover_prototype_walks_the_fake_flow_and_never_claims_more() {
        let state = shared();
        let router = router(state.clone());
        let report = acknowledged(&router).await;
        assert_eq!(report["epoch"], "1");
        assert_eq!(report["generation"], "1");
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        // Dispatched on the fake port: the outcome is unknown until reconciled.
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["operation"]["state"], "reconciling");
        assert_eq!(body["operation"]["may_have_dispatched"], true);
        assert_eq!(body["operation"]["terminal_on_fake_authority"], Value::Null);
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_already_dispatched");
        let (status, body) = admin(&router, "/prototype/failover/reconcile", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["state"], "transfer_prepared");
        let terminal = &body["operation"]["terminal_on_fake_authority"];
        assert_eq!(terminal["epoch"], "2");
        assert_eq!(terminal["phase"], "recovering");
        assert_eq!(terminal["writer_id"], Value::Null);
        assert_eq!(body["operation"]["replacement_started"], false);
        assert_eq!(body["actuating"], false);
        assert_eq!(body["qualified"], false);
        let (status, body) = admin(&router, "/prototype/failover/release", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["slot_released"], true);
        let (status, body) = admin(&router, "/prototype/failover/report", "").await;
        assert_refused(status, &body, "failover_operation_terminal");
        let state = state.lock().unwrap();
        assert_eq!(state.model.port.dispatches, 1);
        assert!(matches!(
            state.model.control.slot,
            Some(Slot::Released { .. })
        ));
    }

    #[tokio::test]
    async fn failover_prototype_acknowledgement_binds_the_exact_report() {
        let state = shared();
        let router = router(state.clone());
        let (_, body) = admin(&router, "/prototype/failover/report", "").await;
        let report = body["operation"]["report"].clone();
        let exact = exact(&report);
        let mut cases = Vec::new();
        for (field, value, code) in [
            (
                "report_digest",
                json!("0".repeat(64)),
                "failover_ack_mismatch",
            ),
            ("report_generation", json!("2"), "failover_ack_mismatch"),
            ("epoch", json!("2"), "failover_ack_mismatch"),
            ("revision", json!("f".repeat(32)), "failover_ack_mismatch"),
            ("report_generation", json!("01"), "invalid_arguments"),
            (
                "report_generation",
                json!("18446744073709551616"),
                "invalid_arguments",
            ),
            ("epoch", json!("+1"), "invalid_arguments"),
            ("epoch", json!(""), "invalid_arguments"),
            ("epoch", json!(1), "invalid_json"),
        ] {
            let mut body = exact.clone();
            body[field] = value;
            cases.push((body, code));
        }
        let mut missing = exact.clone();
        missing.as_object_mut().unwrap().remove("revision");
        cases.push((missing, "invalid_json"));
        for (body, code) in cases {
            let (status, refused) = admin(
                &router,
                "/prototype/failover/acknowledge",
                &body.to_string(),
            )
            .await;
            assert_refused(status, &refused, code);
            assert_eq!(refused["operation"]["acknowledged"], false, "{body}");
        }
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_ack_mismatch");
        let (status, _) = admin(
            &router,
            "/prototype/failover/acknowledge",
            &exact.to_string(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let other = json!({"report_digest": "0".repeat(64)}).to_string();
        let (status, body) = admin(&router, "/prototype/failover/transfer", &other).await;
        assert_refused(status, &body, "failover_ack_mismatch");
        assert_eq!(state.lock().unwrap().model.port.dispatches, 0);
    }

    #[tokio::test]
    async fn failover_prototype_takes_no_fence_or_authority_assertion_from_a_caller() {
        let state = shared();
        let router = router(state.clone());
        let report = acknowledged(&router).await;
        for (key, value) in [
            ("old_replicas", json!(0)),
            ("fence", json!("confirmed")),
            ("authority", json!({"epoch": "2"})),
        ] {
            let mut body = json!({"report_digest": report["digest"]});
            body[key] = value;
            let (status, refused) =
                admin(&router, "/prototype/failover/transfer", &body.to_string()).await;
            assert_refused(status, &refused, "invalid_json");
        }
        for path in ["report", "reconcile", "cancel", "release"] {
            let path = format!("/prototype/failover/{path}");
            let (status, refused) = admin(&router, &path, r#"{"old_replicas":0}"#).await;
            assert_refused(status, &refused, "invalid_json");
        }
        // Only the fake port's own final recheck decides the fence.
        state.lock().unwrap().model.port.writer_stopped = false;
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_fence_unconfirmed");
        assert_eq!(body["operation"]["acknowledged"], false);
        assert_eq!(body["operation"]["state"], "awaiting_report");
        let state = state.lock().unwrap();
        assert_eq!(state.model.port.dispatches, 0);
        assert_eq!(state.model.port.current.record.epoch, 1);
    }

    #[tokio::test]
    async fn failover_prototype_reports_unknown_outcomes_as_refusals() {
        let state = shared();
        let router = router(state.clone());
        let (status, body) = admin(&router, "/prototype/failover/reconcile", "").await;
        assert_refused(status, &body, "failover_not_dispatched");
        let report = acknowledged(&router).await;
        state.lock().unwrap().model.port.apply = false;
        let (status, _) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        for _ in 0..2 {
            let (status, body) = admin(&router, "/prototype/failover/reconcile", "").await;
            assert_refused(status, &body, "failover_indeterminate");
            assert_eq!(body["operation"]["state"], "indeterminate");
        }
        let (status, body) = admin(&router, "/prototype/failover/cancel", "").await;
        assert_refused(status, &body, "failover_indeterminate");
        let (status, body) = admin(&router, "/prototype/failover/release", "").await;
        assert_refused(status, &body, "failover_indeterminate");
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_already_dispatched");
        state.lock().unwrap().model.port.readable = false;
        let (status, body) = admin(&router, "/prototype/failover/reconcile", "").await;
        assert_refused(status, &body, "failover_indeterminate");
        assert_eq!(state.lock().unwrap().model.port.dispatches, 1);
    }

    #[tokio::test]
    async fn failover_prototype_maps_conflict_staleness_and_lifecycle() {
        let state = shared();
        let router = router(state.clone());
        state.lock().unwrap().model.control.guard = Guard::Held("other".into());
        let (status, body) = admin(&router, "/prototype/failover/report", "").await;
        assert_refused(status, &body, "lifecycle_reserved");
        state.lock().unwrap().model.control.guard = Guard::Absent;
        state
            .lock()
            .unwrap()
            .model
            .control
            .target_tenants
            .push("tenant-b".into());
        let (status, body) = admin(&router, "/prototype/failover/report", "").await;
        assert_refused(status, &body, "failover_target_unserialized");
        state.lock().unwrap().model.control.target_tenants.pop();

        let report = acknowledged(&router).await;
        state.lock().unwrap().model.port.advance_head();
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_report_stale");
        assert_eq!(body["operation"]["acknowledged"], false);

        let report = acknowledged(&router).await;
        {
            let mut state = state.lock().unwrap();
            // A successor this operation did not write.
            let mut competitor = state.model.port.current.record.clone();
            competitor.epoch = 2;
            competitor.phase = crate::server::authority::Phase::Recovering;
            competitor.base = competitor.head.take();
            competitor.writer_id = None;
            competitor.claimed_unix_ms = None;
            competitor.revision = "f".repeat(32);
            competitor.validate().unwrap();
            state.model.port.competitor_at_cas = Some(crate::server::authority::Observed {
                record: competitor,
                etag: "competing-etag".into(),
            });
        }
        let (status, _) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let (status, body) = admin(&router, "/prototype/failover/reconcile", "").await;
        assert_refused(status, &body, "failover_conflict");
        assert_eq!(body["operation"]["state"], "conflict");
        assert_eq!(body["operation"]["terminal_on_fake_authority"], Value::Null);
    }

    #[tokio::test]
    async fn failover_prototype_cancel_before_transfer_then_release() {
        let state = shared();
        let router = router(state.clone());
        let report = acknowledged(&router).await;
        let (status, body) = admin(&router, "/prototype/failover/cancel", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["state"], "cancelled");
        let (status, body) = admin(
            &router,
            "/prototype/failover/transfer",
            &transfer_body(&report),
        )
        .await;
        assert_refused(status, &body, "failover_ack_mismatch");
        let (status, body) = admin(&router, "/prototype/failover/report", "").await;
        assert_refused(status, &body, "failover_cancelled");
        let (status, body) = admin(&router, "/prototype/failover/release", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["operation"]["slot_released"], true);
        let state = state.lock().unwrap();
        assert_eq!(state.model.port.dispatches, 0);
        assert_eq!(state.model.port.current.record.epoch, 1);
    }

    #[tokio::test]
    async fn failover_prototype_audits_every_authenticated_attempt() {
        let state = shared();
        let router = router(state.clone());
        call(&router, "POST", "/prototype/failover/report", None, "").await;
        call(
            &router,
            "POST",
            "/prototype/failover/report",
            Some(READER),
            "",
        )
        .await;
        admin(&router, "/prototype/failover/reconcile", "").await;
        admin(&router, "/prototype/failover/report", "").await;
        admin(&router, "/prototype/failover", "").await;
        let audit = state.lock().unwrap().audit.clone();
        assert_eq!(
            audit,
            [
                json!({"event": "failover_prototype", "action": "report", "actor": "read_only_token", "outcome": "read_only"}),
                json!({"event": "failover_prototype", "action": "reconcile", "actor": "admin_token", "outcome": "failover_not_dispatched"}),
                json!({"event": "failover_prototype", "action": "report", "actor": "admin_token", "outcome": "ok"}),
            ]
        );
    }

    #[test]
    fn failover_prototype_matches_the_shared_contract() {
        let contract = contract();
        let mut theirs: Vec<(String, u64)> = contract["refusals"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(code, status)| (code.clone(), status.as_u64().unwrap()))
            .collect();
        let mut ours: Vec<(String, u64)> = REFUSALS
            .iter()
            .map(|(code, status)| ((*code).to_owned(), u64::from(*status)))
            .collect();
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs);
        for error in [
            Error::Acknowledgement,
            Error::Stale,
            Error::Fence,
            Error::Uncertain,
            Error::AlreadyDispatched,
            Error::Cancelled,
            Error::AlreadyTransferred,
            Error::ActuatorUnproven,
            Error::Invalid,
            Error::Reserved,
            Error::GuardHeld,
            Error::Unserialized,
            Error::NotSealed,
            Error::NotPersisted,
            Error::Terminal,
        ] {
            assert!(contract["refusals"].get(code(error)).is_some(), "{error:?}");
        }
        let states: Vec<&str> = contract["states"]
            .as_array()
            .unwrap()
            .iter()
            .map(|state| state.as_str().unwrap())
            .collect();
        assert_eq!(states, STATES.map(|(_, name)| name));
        assert_eq!(Value::Object(envelope()), contract["envelope"]);
    }
}
