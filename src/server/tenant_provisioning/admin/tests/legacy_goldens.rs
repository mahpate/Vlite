//! Reviewer test #8 (S5 slices review): byte goldens of the legacy
//! tenant-deployment REST responses. They were captured at `eb159738`
//! (`220ac92d^`, the last commit before the `transfer` kind), and every later
//! commit must pass them unchanged.
//!
//! Each scenario drives `create`, `set_readers`, `migrate` or `retire`
//! through its nonterminal and terminal states, with and without earlier
//! lifecycle history on the tenant. It records every status, list and action
//! exchange as the request (`>>>`), then the status code, the response
//! headers and the exact body bytes (`<<<`). It also asserts `phase` and
//! `next_step` for each state it reaches. Steps taken outside REST are
//! recorded as `~~~` lines.
//!
//! Masks: the random tenant a `create` allocates (`<tenant-N>`), the receipt
//! digests derived from it (`<receipt-N>`) and the wall-clock
//! `created_unix_ms` (`<clock>`). The `date` and `x-request-id` headers are
//! dropped, and retained request `contents` are shown as a count. Everything
//! else is compared byte for byte.
//!
//! Recapture with `VLITE_CAPTURE_LEGACY_GOLDENS=<dir>`: each scenario then
//! writes `<dir>/<scenario>.txt` and skips its comparison. Capture twice,
//! require identical output, and embed it unedited.
//!
//! Legacy REST has no path to `succeeded` for `set_readers` or `migrate`, or
//! to `retired` for `retire`: those need the plan-anchored actuator. The
//! `retired` view is therefore rendered from a forged terminal record, which
//! only `render` reads. A successful REST cancel seals and releases in one
//! call, so the intermediate states are reached with injected store faults:
//! a refused control-state write leaves a `create` `accepted` (and a refused
//! release leaves it release-pending), and a refused `terminal.json` write
//! leaves a cancel `cancelling`. The actuator's reservation and activation
//! are called directly. Every such step is a `~~~` line.

use super::*;

const CAPTURE: &str = "VLITE_CAPTURE_LEGACY_GOLDENS";
const DROPPED_HEADERS: [&str; 2] = ["date", "x-request-id"];
const DEPLOYMENTS: &str = "/v1/admin/tenant-deployments";
const OPERATIONS: &str = "/v1/admin/tenant-deployment-operations";
const READER: &str = "tenant_deployment_reader_0123456789_ABCDEFGHIJ";

const CREATE_ACCEPTED: &str = "resubmit the same request to reserve the tenant";
const ACCEPTED: &str = "nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)";
const ACCEPTED_PINS: &str = "nothing is reserved: only the plan-anchored actuator reserves, and reader fleets are blocked until reader pin scope is proven (ITEM-008)";
const RESERVED: &str = "cloud execution is blocked (OD-002); cancel to release the reservation";
const RESERVED_PINS: &str = "reader fleets are blocked until reader pin scope is proven (ITEM-008); cancel to release the reservation";
const CANCELLING: &str = "cancel again to seal and release the reservation";
const WITHDRAWN: &str = "cancel again to seal the withdrawal; nothing is reserved";
const ACTIVATED: &str =
    "retire the tenant to undo; delivery and release handlers are not available yet";
const RELEASE_PENDING: &str = "cancel again to release the reservation";
const ENDED: &str = "none: the operation ended";
const RETIRED: &str = "none: the route is removed, the apps are stopped and all data is retained";

/// The recorded exchanges of one scenario, masked as the module describes.
#[derive(Default)]
struct LegacyTranscript {
    text: String,
    masks: Vec<(String, String)>,
}

impl LegacyTranscript {
    /// Learns the masks a response introduces, in order of appearance.
    fn learn(&mut self, body: &Value) {
        let views: Vec<&Value> = match (body.get("operation"), body.get("operations")) {
            (Some(view), _) => vec![view],
            (None, Some(Value::Array(views))) => views.iter().collect(),
            _ => Vec::new(),
        };
        for view in views {
            if let Some(tenant) = view["tenant_id"].as_str().filter(|t| *t != ROUTED) {
                self.mask(tenant, "tenant");
            }
            if let Some(receipt) = view["receipt_digest"].as_str() {
                self.mask(receipt, "receipt");
            }
        }
    }

    fn mask(&mut self, value: &str, kind: &str) {
        if self.masks.iter().any(|(known, _)| known == value) {
            return;
        }
        let prefix = format!("<{kind}-");
        let n = self
            .masks
            .iter()
            .filter(|(_, label)| label.starts_with(&prefix))
            .count();
        self.masks
            .push((value.to_owned(), format!("{prefix}{}>", n + 1)));
    }

    fn masked(&self, text: &str) -> String {
        let mut text = text.to_owned();
        for (value, label) in &self.masks {
            text = text.replace(value, label);
        }
        mask_clock(&text)
    }

    fn note(&mut self, step: &str) {
        self.text.push_str("~~~ ");
        self.text.push_str(step);
        self.text.push_str("\n\n");
    }

    /// One REST exchange through the fixture's router, recorded raw.
    async fn send(
        &mut self,
        f: &Fixture,
        token: Option<&str>,
        method: &str,
        path: &str,
        input: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in &f.headers {
            request = request.header(*name, *value);
        }
        let body = input
            .as_ref()
            .map_or_else(Body::empty, |input| Body::from(input.to_string()));
        let response = f
            .app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let mut headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .filter(|(name, _)| !DROPPED_HEADERS.contains(&name.as_str()))
            .map(|(name, value)| {
                (
                    name.as_str().to_owned(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect();
        headers.sort();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let parsed: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        self.learn(&parsed);

        let mut entry = format!(">>> {method} {path}\n");
        match token {
            Some(TOKEN) => {}
            Some(READER) => entry.push_str("as: read-only token\n"),
            Some(_) => entry.push_str("as: other token\n"),
            None => entry.push_str("as: no authorization\n"),
        }
        if let Some(input) = &input {
            entry.push_str(&shown_request(input));
            entry.push('\n');
        }
        entry.push_str(&format!(
            "<<< {} {}\n",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        ));
        for (name, value) in &headers {
            entry.push_str(&format!("{name}: {value}\n"));
        }
        if bytes.is_empty() {
            entry.push_str("(empty body)");
        } else {
            entry.push_str(&String::from_utf8_lossy(&bytes));
        }
        entry.push_str("\n\n");
        let entry = self.masked(&entry);
        self.text.push_str(&entry);
        (status, parsed)
    }

    /// Compares with `golden`, or writes the capture when [`CAPTURE`] is set.
    fn finish(self, scenario: &str, golden: &str) {
        if let Some(directory) = std::env::var_os(CAPTURE) {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join(format!("{scenario}.txt")), &self.text).unwrap();
            return;
        }
        let golden = golden.replace("\r\n", "\n");
        if self.text != golden {
            let now: Vec<&str> = self.text.lines().collect();
            let then: Vec<&str> = golden.lines().collect();
            let line = now
                .iter()
                .zip(&then)
                .position(|(a, b)| a != b)
                .unwrap_or(now.len().min(then.len()));
            panic!(
                "legacy golden `{scenario}` changed at line {}:\n  now:    {:?}\n  golden: {:?}",
                line + 1,
                now.get(line),
                then.get(line),
            );
        }
    }
}

/// Replaces the digits of every `"created_unix_ms":` value with `<clock>`.
fn mask_clock(text: &str) -> String {
    const FIELD: &str = "\"created_unix_ms\":";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(FIELD) {
        let end = at + FIELD.len();
        out.push_str(&rest[..end]);
        rest = &rest[end..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0 {
            out.push_str("<clock>");
            rest = &rest[digits..];
        }
    }
    out.push_str(rest);
    out
}

/// The request JSON with retained `contents` reduced to a count.
fn shown_request(input: &Value) -> String {
    let mut input = input.clone();
    if let Some(contents) = input.get_mut("contents") {
        let count = contents.as_array().map_or(0, Vec::len);
        *contents = json!(format!("<{count} retained inputs>"));
    }
    input.to_string()
}

fn expect_state(view: &Value, phase: &str, next_step: &str) {
    assert_eq!(view["phase"], phase, "{view}");
    assert_eq!(view["next_step"], next_step, "{view}");
}

fn expect_refusal(status: StatusCode, body: &Value, expected: StatusCode, code: &str) {
    assert_eq!(status, expected, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
}

fn readers_request(key: &str, present: bool) -> Value {
    if present {
        json!({
            "idempotency_key": key,
            "request": {
                "kind": "set_readers",
                "tenant_id": ROUTED,
                "fleet": {
                    "state": "present",
                    "min_replicas": 1,
                    "max_replicas": 2,
                    "reader_profile": sha(PROFILE),
                    "scaling_rule": sha(INIT),
                    "read_routing": "writer_only",
                },
            },
            "contents": [PROFILE, INIT],
        })
    } else {
        json!({
            "idempotency_key": key,
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {"state": "absent"}},
        })
    }
}

const MIGRATION: &str = r#"{"migration":"copy"}"#;
const VERIFICATION: &str = r#"{"verification":"counts"}"#;
const ONBOARDING: &str = r#"{"onboarding":"manual"}"#;

fn migrate_request(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "request": {
            "kind": "migrate",
            "tenant_id": ROUTED,
            "expected_source_route": "c".repeat(64),
            "expected_source_lineage": 1,
            "target_profile": sha(PROFILE),
            "resources": [],
            "migration_profile": sha(MIGRATION),
            "verification_policy": sha(VERIFICATION),
            "onboarding_policy": sha(ONBOARDING),
        },
        "contents": [PROFILE, MIGRATION, VERIFICATION, ONBOARDING],
    })
}

fn retire_request(key: &str) -> Value {
    json!({
        "idempotency_key": key,
        "request": {
            "kind": "retire",
            "tenant_id": ROUTED,
            "expected_receipt": "a".repeat(64),
            "reason": "decommission",
            "data_disposition": "retain",
        },
    })
}

async fn submit_to(
    t: &mut LegacyTranscript,
    f: &Fixture,
    path: &str,
    input: Value,
    expected: StatusCode,
) -> Value {
    let (status, body) = t.send(f, Some(TOKEN), "POST", path, Some(input)).await;
    assert_eq!(status, expected, "{body}");
    body["operation"].clone()
}

async fn status_of(t: &mut LegacyTranscript, f: &Fixture, view: &Value) -> Value {
    let path = format!("{OPERATIONS}/{}", view["operation_id"].as_str().unwrap());
    let (status, body) = t.send(f, Some(TOKEN), "GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["operation"].clone()
}

/// An action quoting `view`'s tokens, as `Fixture::action` sends it.
async fn act_on(
    t: &mut LegacyTranscript,
    f: &Fixture,
    view: &Value,
    verb: &str,
    key: &str,
    extra: Value,
) -> (StatusCode, Value) {
    let mut input = json!({
        "idempotency_key": key,
        "expected_operation_generation": view["operation_generation"],
        "expected_lifecycle_generation": view["lifecycle_generation"],
        "expected_receipt": view["receipt_digest"],
    });
    for (name, value) in extra.as_object().unwrap() {
        input[name] = value.clone();
    }
    let path = format!(
        "{OPERATIONS}/{}/{verb}",
        view["operation_id"].as_str().unwrap()
    );
    t.send(f, Some(TOKEN), "POST", &path, Some(input)).await
}

fn intent_of(f: &Fixture, view: &Value) -> Intent {
    f.deployments()
        .ops
        .load(view["operation_id"].as_str().unwrap())
        .unwrap()
        .intent
}

/// The plan-anchored actuator's reservation, which legacy REST never makes
/// for a non-create kind.
fn reserve_out_of_band(t: &mut LegacyTranscript, f: &Fixture, view: &Value) {
    t.note("reserve(): the actuator reserves the tenant for this operation");
    let d = f.deployments();
    reserve(&d.ops, &d.objects, &intent_of(f, view), NOW).unwrap();
}

/// A cancel whose seal is refused after the cancellation was requested (or
/// the unreserved operation withdrawn), leaving the operation `cancelling`.
async fn cancel_until_sealed_fails(
    t: &mut LegacyTranscript,
    f: &Fixture,
    view: &Value,
    key: &str,
    next_step: &str,
) -> Value {
    t.note("fault: the next terminal.json write is refused");
    f.memory
        .fault(Op::Put, "terminal.json", Fault::Refuse, 0, 1);
    let (status, body) = act_on(t, f, view, "cancel", key, json!({})).await;
    assert!(status.is_server_error(), "{status} {body}");
    let current = status_of(t, f, view).await;
    expect_state(&current, "cancelling", next_step);
    assert_eq!(current["observed"]["terminal"], false);
    current
}

/// Rewrites a sealed `cancelled` terminal record as `retired`.
fn forge_retired(t: &mut LegacyTranscript, f: &Fixture, view: &Value) {
    t.note("forge: the sealed cancelled terminal record is rewritten as retired");
    let name = format!(
        "{PREFIX}/operations/{}/terminal.json",
        view["operation_id"].as_str().unwrap()
    );
    let text = String::from_utf8(f.memory.raw(&name).unwrap()).unwrap();
    let from = r#""outcome":{"state":"cancelled"}"#;
    assert!(text.contains(from), "{text}");
    let forged = text.replace(from, r#""outcome":{"state":"retired"}"#);
    f.memory.set_raw(&name, forged.as_bytes());
}

#[tokio::test]
async fn legacy_golden_create_reserve_cancel() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let request = create_request("onboard-contoso", "contoso");

    t.note("fault: the next control-state write (the reservation) is refused");
    f.memory.fault(Op::Put, CONTROL, Fault::Refuse, 0, 1);
    let (status, body) = t
        .send(&f, Some(TOKEN), "POST", DEPLOYMENTS, Some(request.clone()))
        .await;
    assert!(status.is_server_error(), "{status} {body}");
    let (status, body) = t.send(&f, Some(TOKEN), "GET", OPERATIONS, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let accepted = body["operations"][0].clone();
    expect_state(&accepted, "accepted", CREATE_ACCEPTED);
    let shown = status_of(&mut t, &f, &accepted).await;
    expect_state(&shown, "accepted", CREATE_ACCEPTED);
    let (status, body) = act_on(&mut t, &f, &accepted, "cancel", "cancel-0", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );

    let reserved = submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        request.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&reserved, "reserved", RESERVED);
    let (status, body) = act_on(&mut t, &f, &reserved, "resume", "resume-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "reserved", RESERVED);

    let cancelling = cancel_until_sealed_fails(&mut t, &f, &reserved, "cancel-1", CANCELLING).await;
    let (status, body) = act_on(&mut t, &f, &cancelling, "cancel", "cancel-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);
    let cancelled = status_of(&mut t, &f, &cancelling).await;
    expect_state(&cancelled, "cancelled", ENDED);

    // History: the same request returns the ended operation.
    let replay = submit_to(&mut t, &f, DEPLOYMENTS, request, StatusCode::OK).await;
    expect_state(&replay, "cancelled", ENDED);
    let (status, body) = act_on(&mut t, &f, &cancelled, "cancel", "cancel-3", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "operation_terminal");
    let (status, body) = act_on(&mut t, &f, &cancelled, "resume", "resume-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);

    t.finish("create_reserve_cancel", GOLDEN_CREATE_RESERVE_CANCEL);
}

#[tokio::test]
async fn legacy_golden_create_release_pending() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let request = create_request("onboard-contoso", "contoso");
    submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        request.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    let reserved = submit_to(&mut t, &f, DEPLOYMENTS, request, StatusCode::ACCEPTED).await;
    expect_state(&reserved, "reserved", RESERVED);

    t.note("fault: the second control-state write (the release) is refused");
    f.memory.fault(Op::Put, CONTROL, Fault::Refuse, 1, 1);
    let (status, body) = act_on(&mut t, &f, &reserved, "cancel", "cancel-lost", json!({})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    let pending = status_of(&mut t, &f, &reserved).await;
    expect_state(&pending, "cancelled", RELEASE_PENDING);
    assert_eq!(pending["observed"]["release_pending"], true);

    let (status, body) = act_on(&mut t, &f, &reserved, "cancel", "recover-stale", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "operation_generation_stale",
    );
    let (status, body) = act_on(&mut t, &f, &pending, "cancel", "recover-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let recovered = body["operation"].clone();
    expect_state(&recovered, "cancelled", ENDED);
    let (status, body) = act_on(&mut t, &f, &reserved, "cancel", "cancel-lost", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);
    let (status, body) = act_on(&mut t, &f, &recovered, "cancel", "recover-2", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "operation_terminal");

    t.finish("create_release_pending", GOLDEN_CREATE_RELEASE_PENDING);
}

#[tokio::test]
async fn legacy_golden_create_activated_and_succeeded() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let request = create_request("onboard-fabrikam", "fabrikam");
    submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        request.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    let reserved = submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        request.clone(),
        StatusCode::ACCEPTED,
    )
    .await;

    t.note("activate(): a dedicated route at lineage 1, proof ab x32");
    let d = f.deployments();
    let intent = intent_of(&f, &reserved);
    let route = Route {
        reader: None,
        ..Route::dedicated_for_test(&intent.tenant_id, 1)
    };
    activate(&d.ops, &d.objects, &intent, &route, &"ab".repeat(32), NOW).unwrap();
    let activated = status_of(&mut t, &f, &reserved).await;
    expect_state(&activated, "activated", ACTIVATED);
    assert!(activated["receipt_digest"].is_string());
    let (status, body) = act_on(&mut t, &f, &activated, "cancel", "cancel-1", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "retirement_required");
    let (status, body) = act_on(&mut t, &f, &activated, "resume", "cancel-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "activated", ACTIVATED);
    let replay = submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        request.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&replay, "activated", ACTIVATED);

    t.note("release(): the operation seals succeeded and releases its slot");
    d.ops.release(&d.objects, &intent, NOW).unwrap();
    let succeeded = status_of(&mut t, &f, &activated).await;
    expect_state(&succeeded, "succeeded", ENDED);
    let (status, body) = act_on(&mut t, &f, &succeeded, "cancel", "cancel-2", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "operation_terminal");
    let replay = submit_to(&mut t, &f, DEPLOYMENTS, request, StatusCode::OK).await;
    expect_state(&replay, "succeeded", ENDED);

    t.finish(
        "create_activated_succeeded",
        GOLDEN_CREATE_ACTIVATED_SUCCEEDED,
    );
}

#[tokio::test]
async fn legacy_golden_set_readers_absent() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let path = format!("{DEPLOYMENTS}/{ROUTED}/readers");

    let accepted = submit_to(
        &mut t,
        &f,
        &path,
        readers_request("readers-1", false),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&accepted, "accepted", ACCEPTED);
    let (status, body) = act_on(&mut t, &f, &accepted, "resume", "resume-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "accepted", ACCEPTED);
    reserve_out_of_band(&mut t, &f, &accepted);
    let reserved = status_of(&mut t, &f, &accepted).await;
    expect_state(&reserved, "reserved", RESERVED);
    let cancelling = cancel_until_sealed_fails(&mut t, &f, &reserved, "cancel-1", CANCELLING).await;
    let (status, body) = act_on(&mut t, &f, &cancelling, "cancel", "cancel-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);

    // History: a second operation on the same tenant, withdrawn unreserved.
    let second = submit_to(
        &mut t,
        &f,
        &path,
        readers_request("readers-2", false),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&second, "accepted", ACCEPTED);
    assert_ne!(second["lifecycle_generation"], 0);
    let withdrawn = cancel_until_sealed_fails(&mut t, &f, &second, "withdraw-1", WITHDRAWN).await;
    let (status, body) = act_on(&mut t, &f, &withdrawn, "cancel", "withdraw-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);
    let ended = status_of(&mut t, &f, &withdrawn).await;
    expect_state(&ended, "cancelled", ENDED);

    t.finish("set_readers_absent", GOLDEN_SET_READERS_ABSENT);
}

#[tokio::test]
async fn legacy_golden_set_readers_present() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let path = format!("{DEPLOYMENTS}/{ROUTED}/readers");

    let accepted = submit_to(
        &mut t,
        &f,
        &path,
        readers_request("readers-1", true),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&accepted, "accepted", ACCEPTED_PINS);
    let (status, body) = act_on(&mut t, &f, &accepted, "resume", "resume-1", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "pin_scope_unproven");
    let (status, body) = act_on(&mut t, &f, &accepted, "cancel", "withdraw-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let withdrawn = body["operation"].clone();
    expect_state(&withdrawn, "cancelled", ENDED);
    assert_eq!(withdrawn["observed"]["reserved"], false);
    let (status, body) = act_on(&mut t, &f, &withdrawn, "cancel", "withdraw-2", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "operation_terminal");

    // History: a second operation, reserved by the actuator, then cancelled.
    let second = submit_to(
        &mut t,
        &f,
        &path,
        readers_request("readers-2", true),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&second, "accepted", ACCEPTED_PINS);
    reserve_out_of_band(&mut t, &f, &second);
    let reserved = status_of(&mut t, &f, &second).await;
    expect_state(&reserved, "reserved", RESERVED_PINS);
    let (status, body) = act_on(&mut t, &f, &reserved, "resume", "resume-2", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "pin_scope_unproven");
    let (status, body) = act_on(&mut t, &f, &reserved, "cancel", "cancel-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);

    t.finish("set_readers_present", GOLDEN_SET_READERS_PRESENT);
}

#[tokio::test]
async fn legacy_golden_migrate() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let path = format!("{DEPLOYMENTS}/{ROUTED}/migrations");

    let accepted = submit_to(
        &mut t,
        &f,
        &path,
        migrate_request("migrate-1"),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&accepted, "accepted", ACCEPTED);
    let (status, body) = act_on(&mut t, &f, &accepted, "cancel", "cancel-0", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );
    let (status, body) = act_on(&mut t, &f, &accepted, "rollback", "rollback-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );
    let (status, body) = act_on(&mut t, &f, &accepted, "release", "release-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "irreversible_ack_required",
    );
    let (status, body) = act_on(
        &mut t,
        &f,
        &accepted,
        "release",
        "release-2",
        json!({"ack_irreversible": true}),
    )
    .await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );
    let (status, body) = act_on(&mut t, &f, &accepted, "resume", "resume-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "accepted", ACCEPTED);

    reserve_out_of_band(&mut t, &f, &accepted);
    let reserved = status_of(&mut t, &f, &accepted).await;
    expect_state(&reserved, "reserved", RESERVED);
    let cancelling = cancel_until_sealed_fails(&mut t, &f, &reserved, "cancel-1", CANCELLING).await;
    let (status, body) = act_on(&mut t, &f, &cancelling, "cancel", "cancel-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);

    // History: a second migration on the same tenant.
    let second = submit_to(
        &mut t,
        &f,
        &path,
        migrate_request("migrate-2"),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&second, "accepted", ACCEPTED);
    assert_ne!(second["lifecycle_generation"], 0);
    let (status, body) = act_on(&mut t, &f, &second, "cancel", "cancel-3", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );

    t.finish("migrate", GOLDEN_MIGRATE);
}

#[tokio::test]
async fn legacy_golden_retire() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let path = format!("{DEPLOYMENTS}/{ROUTED}/retire");

    let accepted = submit_to(
        &mut t,
        &f,
        &path,
        retire_request("retire-1"),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&accepted, "accepted", ACCEPTED);
    let withdrawn = cancel_until_sealed_fails(&mut t, &f, &accepted, "withdraw-1", WITHDRAWN).await;
    assert_eq!(withdrawn["observed"]["reserved"], false);
    let (status, body) = act_on(&mut t, &f, &withdrawn, "cancel", "withdraw-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let cancelled = body["operation"].clone();
    expect_state(&cancelled, "cancelled", ENDED);

    // History: a second retirement, reserved by the actuator, then cancelled.
    let second = submit_to(
        &mut t,
        &f,
        &path,
        retire_request("retire-2"),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&second, "accepted", ACCEPTED);
    // An unreserved withdrawal never advanced the tenant's lifecycle.
    assert_eq!(
        second["lifecycle_generation"],
        accepted["lifecycle_generation"]
    );
    reserve_out_of_band(&mut t, &f, &second);
    let reserved = status_of(&mut t, &f, &second).await;
    expect_state(&reserved, "reserved", RESERVED);
    let cancelling = cancel_until_sealed_fails(&mut t, &f, &reserved, "cancel-1", CANCELLING).await;
    let (status, body) = act_on(&mut t, &f, &cancelling, "cancel", "cancel-2", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    expect_state(&body["operation"], "cancelled", ENDED);

    forge_retired(&mut t, &f, &cancelled);
    let retired = status_of(&mut t, &f, &cancelled).await;
    expect_state(&retired, "retired", RETIRED);
    let (status, body) = act_on(&mut t, &f, &retired, "cancel", "cancel-3", json!({})).await;
    expect_refusal(status, &body, StatusCode::CONFLICT, "operation_terminal");

    t.finish("retire", GOLDEN_RETIRE);
}

#[tokio::test]
async fn legacy_golden_list() {
    let f = fixture();
    let mut t = LegacyTranscript::default();
    let (status, body) = t.send(&f, Some(TOKEN), "GET", OPERATIONS, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, json!({"operations": [], "next_after": null}));

    let create = create_request("onboard-contoso", "contoso");
    submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        create.clone(),
        StatusCode::ACCEPTED,
    )
    .await;
    submit_to(&mut t, &f, DEPLOYMENTS, create, StatusCode::ACCEPTED).await;
    let readers = format!("{DEPLOYMENTS}/{ROUTED}/readers");
    submit_to(
        &mut t,
        &f,
        &readers,
        readers_request("readers-1", false),
        StatusCode::ACCEPTED,
    )
    .await;
    let migrations = format!("{DEPLOYMENTS}/{ROUTED}/migrations");
    submit_to(
        &mut t,
        &f,
        &migrations,
        migrate_request("migrate-1"),
        StatusCode::ACCEPTED,
    )
    .await;
    let retire = format!("{DEPLOYMENTS}/{ROUTED}/retire");
    let retiring = submit_to(
        &mut t,
        &f,
        &retire,
        retire_request("retire-1"),
        StatusCode::ACCEPTED,
    )
    .await;
    let (status, body) = act_on(&mut t, &f, &retiring, "cancel", "withdraw-1", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, all) = t.send(&f, Some(TOKEN), "GET", OPERATIONS, None).await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert_eq!(all["operations"].as_array().unwrap().len(), 4);
    assert_eq!(all["next_after"], Value::Null);
    let mut phases: Vec<(String, String)> = all["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|view| {
            (
                view["kind"].as_str().unwrap().to_owned(),
                view["phase"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    phases.sort();
    assert_eq!(
        phases,
        [
            ("create", "reserved"),
            ("migrate", "accepted"),
            ("retire", "cancelled"),
            ("set_readers", "accepted"),
        ]
        .map(|(kind, phase)| (kind.to_owned(), phase.to_owned()))
    );

    let (status, first) = t
        .send(
            &f,
            Some(TOKEN),
            "GET",
            &format!("{OPERATIONS}?limit=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let cursor = first["next_after"].as_str().unwrap().to_owned();
    let (status, second) = t
        .send(
            &f,
            Some(TOKEN),
            "GET",
            &format!("{OPERATIONS}?after={cursor}&limit=2"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let cursor = second["next_after"].as_str().unwrap().to_owned();
    let (status, last) = t
        .send(
            &f,
            Some(TOKEN),
            "GET",
            &format!("{OPERATIONS}?after={cursor}&limit=100"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{last}");
    assert_eq!(last["operations"].as_array().unwrap().len(), 1);
    assert_eq!(last["next_after"], Value::Null);

    for query in [
        "limit=0",
        "limit=101",
        "limit=many",
        "colour=blue",
        "after=zz",
    ] {
        let (status, body) = t
            .send(
                &f,
                Some(TOKEN),
                "GET",
                &format!("{OPERATIONS}?{query}"),
                None,
            )
            .await;
        expect_refusal(status, &body, StatusCode::BAD_REQUEST, "invalid_query");
    }

    t.finish("list", GOLDEN_LIST);
}

#[tokio::test]
async fn legacy_golden_refusals() {
    let mut t = LegacyTranscript::default();

    t.note("server without tenant deployments configured");
    let unconfigured = fixture_with(false, Some(TOKEN));
    let (status, body) = t
        .send(&unconfigured, Some(TOKEN), "GET", OPERATIONS, None)
        .await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "tenant_deployments_not_configured",
    );
    let (status, body) = t
        .send(
            &unconfigured,
            Some(TOKEN),
            "POST",
            DEPLOYMENTS,
            Some(create_request("onboard-contoso", "contoso")),
        )
        .await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "tenant_deployments_not_configured",
    );

    t.note("configured server");
    let f = fixture();
    let (status, body) = t.send(&f, None, "GET", OPERATIONS, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let (status, body) = t
        .send(
            &f,
            None,
            "POST",
            DEPLOYMENTS,
            Some(create_request("onboard-contoso", "contoso")),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    t.note("a read-only admin token is configured");
    f.service.admin.auth.lock().unwrap().read_only = Some(BearerToken::new(READER).unwrap());
    let (status, body) = t.send(&f, Some(READER), "GET", OPERATIONS, None).await;
    expect_refusal(status, &body, StatusCode::FORBIDDEN, "read_only");
    let (status, body) = t
        .send(
            &f,
            Some(READER),
            "POST",
            DEPLOYMENTS,
            Some(create_request("onboard-contoso", "contoso")),
        )
        .await;
    expect_refusal(status, &body, StatusCode::FORBIDDEN, "read_only");

    let reserved = submit_to(
        &mut t,
        &f,
        DEPLOYMENTS,
        create_request("onboard-contoso", "contoso"),
        StatusCode::ACCEPTED,
    )
    .await;
    expect_state(&reserved, "reserved", RESERVED);
    let id = reserved["operation_id"].as_str().unwrap().to_owned();
    for path in [
        format!("{OPERATIONS}/not-an-operation"),
        format!("{OPERATIONS}/{}", "0".repeat(32)),
    ] {
        let (status, body) = t.send(&f, Some(TOKEN), "GET", &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, body) = act_on(&mut t, &f, &reserved, "explode", "explode-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::NOT_FOUND,
        "tenant_deployment_action_unknown",
    );
    let mut stale = reserved.clone();
    stale["operation_generation"] = json!(7);
    let (status, body) = act_on(&mut t, &f, &stale, "resume", "resume-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "operation_generation_stale",
    );
    let (status, body) = act_on(&mut t, &f, &reserved, "rollback", "rollback-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::CONFLICT,
        "transition_unavailable",
    );
    let (status, body) = act_on(&mut t, &f, &reserved, "release", "release-1", json!({})).await;
    expect_refusal(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "irreversible_ack_required",
    );
    let shown = status_of(&mut t, &f, &json!({"operation_id": id})).await;
    expect_state(&shown, "reserved", RESERVED);

    let readers = format!("{DEPLOYMENTS}/{ROUTED}/readers");
    let (status, body) = t
        .send(
            &f,
            Some(TOKEN),
            "POST",
            &readers,
            Some(retire_request("mismatch-1")),
        )
        .await;
    expect_refusal(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "operation_request_invalid",
    );
    let other = format!("{DEPLOYMENTS}/{}/readers", "1".repeat(32));
    let (status, body) = t
        .send(
            &f,
            Some(TOKEN),
            "POST",
            &other,
            Some(readers_request("mismatch-2", false)),
        )
        .await;
    expect_refusal(
        status,
        &body,
        StatusCode::UNPROCESSABLE_ENTITY,
        "operation_request_invalid",
    );

    t.finish("refusals", GOLDEN_REFUSALS);
}

const GOLDEN_CREATE_RESERVE_CANCEL: &str = r##"~~~ fault: the next control-state write (the reservation) is refused

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 93
content-type: application/json
{"error":{"code":"control_state_unavailable","message":"control state could not be written"}}

>>> GET /v1/admin/tenant-deployment-operations
<<< 200 OK
cache-control: no-store
content-length: 924
content-type: application/json
{"next_after":null,"operations":[{"control_generation":1,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":0,"next_step":"resubmit the same request to reserve the tenant","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"accepted","receipt_digest":null,"tenant_id":"<tenant-1>"}]}

>>> GET /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369
<<< 200 OK
cache-control: no-store
content-length: 903
content-type: application/json
{"operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":0,"next_step":"resubmit the same request to reserve the tenant","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"accepted","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-0"}
<<< 409 Conflict
cache-control: no-store
content-length: 150
content-type: application/json
{"error":{"code":"transition_unavailable","message":"cancel needs this operation to hold the tenant reservation; resubmit the request to reserve it"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 942
content-type: application/json
{"duplicate":true,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/resume
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"resume-1"}
<<< 200 OK
cache-control: no-store
content-length: 943
content-type: application/json
{"action":"resume","operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369
<<< 200 OK
cache-control: no-store
content-length: 904
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cancel again to seal and release the reservation","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelling","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-2"}
<<< 200 OK
cache-control: no-store
content-length: 899
content-type: application/json
{"action":"cancel","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> GET /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369
<<< 200 OK
cache-control: no-store
content-length: 881
content-type: application/json
{"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 200 OK
cache-control: no-store
content-length: 898
content-type: application/json
{"duplicate":true,"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-3"}
<<< 409 Conflict
cache-control: no-store
content-length: 83
content-type: application/json
{"error":{"code":"operation_terminal","message":"the operation has already ended"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/resume
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"resume-2"}
<<< 200 OK
cache-control: no-store
content-length: 899
content-type: application/json
{"action":"resume","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

"##;

const GOLDEN_CREATE_RELEASE_PENDING: &str = r##">>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 943
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 942
content-type: application/json
{"duplicate":true,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

~~~ fault: the second control-state write (the release) is refused

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-lost"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 93
content-type: application/json
{"error":{"code":"control_state_unavailable","message":"control state could not be written"}}

>>> GET /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369
<<< 200 OK
cache-control: no-store
content-length: 892
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cancel again to release the reservation","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":true,"reserved":true,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"recover-stale"}
<<< 409 Conflict
cache-control: no-store
content-length: 122
content-type: application/json
{"error":{"code":"operation_generation_stale","message":"the operation changed since it was read; read its status again"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"recover-1"}
<<< 200 OK
cache-control: no-store
content-length: 899
content-type: application/json
{"action":"cancel","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-lost"}
<<< 200 OK
cache-control: no-store
content-length: 899
content-type: application/json
{"action":"cancel","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":false,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"cancelled","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"recover-2"}
<<< 409 Conflict
cache-control: no-store
content-length: 83
content-type: application/json
{"error":{"code":"operation_terminal","message":"the operation has already ended"}}

"##;

const GOLDEN_CREATE_ACTIVATED_SUCCEEDED: &str = r##">>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-fabrikam","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 944
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-fabrikam","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 943
content-type: application/json
{"duplicate":true,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

~~~ activate(): a dedicated route at lineage 1, proof ab x32

>>> GET /v1/admin/tenant-deployment-operations/8df8a0fb4a42ef4ad8b3ab321bc859e3
<<< 200 OK
cache-control: no-store
content-length: 996
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"retire the tenant to undo; delivery and release handlers are not available yet","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"activated","receipt_digest":"<receipt-1>","tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/8df8a0fb4a42ef4ad8b3ab321bc859e3/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":"<receipt-1>","idempotency_key":"cancel-1"}
<<< 409 Conflict
cache-control: no-store
content-length: 121
content-type: application/json
{"error":{"code":"retirement_required","message":"the operation already activated its route; retire the tenant instead"}}

>>> POST /v1/admin/tenant-deployment-operations/8df8a0fb4a42ef4ad8b3ab321bc859e3/resume
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":"<receipt-1>","idempotency_key":"cancel-1"}
<<< 200 OK
cache-control: no-store
content-length: 1014
content-type: application/json
{"action":"resume","operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"retire the tenant to undo; delivery and release handlers are not available yet","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"activated","receipt_digest":"<receipt-1>","tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-fabrikam","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 1013
content-type: application/json
{"duplicate":true,"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"retire the tenant to undo; delivery and release handlers are not available yet","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"activated","receipt_digest":"<receipt-1>","tenant_id":"<tenant-1>"}}

~~~ release(): the operation seals succeeded and releases its slot

>>> GET /v1/admin/tenant-deployment-operations/8df8a0fb4a42ef4ad8b3ab321bc859e3
<<< 200 OK
cache-control: no-store
content-length: 943
content-type: application/json
{"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"succeeded","receipt_digest":"<receipt-1>","tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployment-operations/8df8a0fb4a42ef4ad8b3ab321bc859e3/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":"<receipt-1>","idempotency_key":"cancel-2"}
<<< 409 Conflict
cache-control: no-store
content-length: 83
content-type: application/json
{"error":{"code":"operation_terminal","message":"the operation has already ended"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-fabrikam","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 200 OK
cache-control: no-store
content-length: 960
content-type: application/json
{"duplicate":true,"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"fabrikam","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"8df8a0fb4a42ef4ad8b3ab321bc859e3","phase":"succeeded","receipt_digest":"<receipt-1>","tenant_id":"<tenant-1>"}}

"##;

const GOLDEN_SET_READERS_ABSENT: &str = r##">>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"idempotency_key":"readers-1","request":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 702
content-type: application/json
{"duplicate":false,"operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/resume
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"resume-1"}
<<< 200 OK
cache-control: no-store
content-length: 702
content-type: application/json
{"action":"resume","operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ reserve(): the actuator reserves the tenant for this operation

>>> GET /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920
<<< 200 OK
cache-control: no-store
content-length: 651
content-type: application/json
{"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"reserved","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920
<<< 200 OK
cache-control: no-store
content-length: 630
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"cancel again to seal and release the reservation","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"cancelling","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-2"}
<<< 200 OK
cache-control: no-store
content-length: 625
content-type: application/json
{"action":"cancel","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"idempotency_key":"readers-2","request":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 702
content-type: application/json
{"duplicate":false,"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"withdraw-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6
<<< 200 OK
cache-control: no-store
content-length: 639
content-type: application/json
{"operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"cancel again to seal the withdrawal; nothing is reserved","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"cancelling","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"withdraw-2"}
<<< 200 OK
cache-control: no-store
content-length: 624
content-type: application/json
{"action":"cancel","operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> GET /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6
<<< 200 OK
cache-control: no-store
content-length: 606
content-type: application/json
{"operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

"##;

const GOLDEN_SET_READERS_PRESENT: &str = r##">>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"contents":"<2 retained inputs>","idempotency_key":"readers-1","request":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 966
content-type: application/json
{"duplicate":false,"operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and reader fleets are blocked until reader pin scope is proven (ITEM-008)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/resume
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"resume-1"}
<<< 409 Conflict
cache-control: no-store
content-length: 277
content-type: application/json
{"error":{"code":"pin_scope_unproven","message":"reader fleets are denied: isolated reader-pin objects and an opt-in runtime path exist, but production pin-scope proofs and effective grant and mount enforcement are not qualified (ITEM-008); cancel to release the reservation"}}

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"withdraw-1"}
<<< 200 OK
cache-control: no-store
content-length: 854
content-type: application/json
{"action":"cancel","operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/e30a333b9604b60ca3a2ee64e758e920/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"withdraw-2"}
<<< 409 Conflict
cache-control: no-store
content-length: 83
content-type: application/json
{"error":{"code":"operation_terminal","message":"the operation has already ended"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"contents":"<2 retained inputs>","idempotency_key":"readers-2","request":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 966
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and reader fleets are blocked until reader pin scope is proven (ITEM-008)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ reserve(): the actuator reserves the tenant for this operation

>>> GET /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6
<<< 200 OK
cache-control: no-store
content-length: 915
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"reader fleets are blocked until reader pin scope is proven (ITEM-008); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"reserved","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6/resume
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"resume-2"}
<<< 409 Conflict
cache-control: no-store
content-length: 277
content-type: application/json
{"error":{"code":"pin_scope_unproven","message":"reader fleets are denied: isolated reader-pin objects and an opt-in runtime path exist, but production pin-scope proofs and effective grant and mount enforcement are not qualified (ITEM-008); cancel to release the reservation"}}

>>> POST /v1/admin/tenant-deployment-operations/1e64fcc088d00a912b905eb95256d5b6/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-1"}
<<< 200 OK
cache-control: no-store
content-length: 855
content-type: application/json
{"action":"cancel","operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"fleet":{"max_replicas":2,"min_replicas":1,"read_routing":"writer_only","reader_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","scaling_rule":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","state":"present"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"1e64fcc088d00a912b905eb95256d5b6","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

"##;

const GOLDEN_MIGRATE: &str = r##">>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/migrations
{"contents":"<4 retained inputs>","idempotency_key":"migrate-1","request":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"}}
<<< 202 Accepted
cache-control: no-store
content-length: 1148
content-type: application/json
{"duplicate":false,"operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-0"}
<<< 409 Conflict
cache-control: no-store
content-length: 159
content-type: application/json
{"error":{"code":"transition_unavailable","message":"cancel needs this operation to hold the tenant reservation; only its plan-anchored actuator reserves it"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/rollback
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"rollback-1"}
<<< 409 Conflict
cache-control: no-store
content-length: 105
content-type: application/json
{"error":{"code":"transition_unavailable","message":"rollback needs migration orchestration (EPIC-006)"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/release
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"release-1"}
<<< 422 Unprocessable Entity
cache-control: no-store
content-length: 115
content-type: application/json
{"error":{"code":"irreversible_ack_required","message":"release is irreversible and needs ack_irreversible: true"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/release
{"ack_irreversible":true,"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"release-2"}
<<< 409 Conflict
cache-control: no-store
content-length: 104
content-type: application/json
{"error":{"code":"transition_unavailable","message":"release needs migration orchestration (EPIC-006)"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/resume
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"resume-1"}
<<< 200 OK
cache-control: no-store
content-length: 1148
content-type: application/json
{"action":"resume","operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ reserve(): the actuator reserves the tenant for this operation

>>> GET /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e
<<< 200 OK
cache-control: no-store
content-length: 1097
content-type: application/json
{"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"reserved","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e
<<< 200 OK
cache-control: no-store
content-length: 1076
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":1,"next_step":"cancel again to seal and release the reservation","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"cancelling","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/a47052ca00b7322f8b628d69212d563e/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-2"}
<<< 200 OK
cache-control: no-store
content-length: 1071
content-type: application/json
{"action":"cancel","operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/migrations
{"contents":"<4 retained inputs>","idempotency_key":"migrate-2","request":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"}}
<<< 202 Accepted
cache-control: no-store
content-length: 1148
content-type: application/json
{"duplicate":false,"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":1,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a85a494a113f31c6d2a0f5dbf8d7a114","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/a85a494a113f31c6d2a0f5dbf8d7a114/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-3"}
<<< 409 Conflict
cache-control: no-store
content-length: 159
content-type: application/json
{"error":{"code":"transition_unavailable","message":"cancel needs this operation to hold the tenant reservation; only its plan-anchored actuator reserves it"}}

"##;

const GOLDEN_RETIRE: &str = r##">>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/retire
{"idempotency_key":"retire-1","request":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 803
content-type: application/json
{"duplicate":false,"operation":{"control_generation":1,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"withdraw-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f
<<< 200 OK
cache-control: no-store
content-length: 740
content-type: application/json
{"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"cancel again to seal the withdrawal; nothing is reserved","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"cancelling","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"withdraw-2"}
<<< 200 OK
cache-control: no-store
content-length: 725
content-type: application/json
{"action":"cancel","operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/retire
{"idempotency_key":"retire-2","request":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 803
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"c856de34f108a0c465093a60c6289bdd","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ reserve(): the actuator reserves the tenant for this operation

>>> GET /v1/admin/tenant-deployment-operations/c856de34f108a0c465093a60c6289bdd
<<< 200 OK
cache-control: no-store
content-length: 752
content-type: application/json
{"operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"c856de34f108a0c465093a60c6289bdd","phase":"reserved","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ fault: the next terminal.json write is refused

>>> POST /v1/admin/tenant-deployment-operations/c856de34f108a0c465093a60c6289bdd/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"cancel-1"}
<<< 503 Service Unavailable
cache-control: no-store
content-length: 97
content-type: application/json
{"error":{"code":"operation_store_unavailable","message":"operation store could not be reached"}}

>>> GET /v1/admin/tenant-deployment-operations/c856de34f108a0c465093a60c6289bdd
<<< 200 OK
cache-control: no-store
content-length: 731
content-type: application/json
{"operation":{"control_generation":4,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":1,"next_step":"cancel again to seal and release the reservation","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":1,"operation_id":"c856de34f108a0c465093a60c6289bdd","phase":"cancelling","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/c856de34f108a0c465093a60c6289bdd/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-2"}
<<< 200 OK
cache-control: no-store
content-length: 726
content-type: application/json
{"action":"cancel","operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":1,"next_step":"none: the operation ended","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"c856de34f108a0c465093a60c6289bdd","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

~~~ forge: the sealed cancelled terminal record is rewritten as retired

>>> GET /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f
<<< 200 OK
cache-control: no-store
content-length: 753
content-type: application/json
{"operation":{"control_generation":5,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":1,"next_step":"none: the route is removed, the apps are stopped and all data is retained","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"retired","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f/cancel
{"expected_lifecycle_generation":1,"expected_operation_generation":1,"expected_receipt":null,"idempotency_key":"cancel-3"}
<<< 409 Conflict
cache-control: no-store
content-length: 83
content-type: application/json
{"error":{"code":"operation_terminal","message":"the operation has already ended"}}

"##;

const GOLDEN_LIST: &str = r##">>> GET /v1/admin/tenant-deployment-operations
<<< 200 OK
cache-control: no-store
content-length: 35
content-type: application/json
{"next_after":null,"operations":[]}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 943
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 942
content-type: application/json
{"duplicate":true,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"idempotency_key":"readers-1","request":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 702
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/migrations
{"contents":"<4 retained inputs>","idempotency_key":"migrate-1","request":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"}}
<<< 202 Accepted
cache-control: no-store
content-length: 1148
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/retire
{"idempotency_key":"retire-1","request":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 202 Accepted
cache-control: no-store
content-length: 803
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> POST /v1/admin/tenant-deployment-operations/7645c515ca62d6c5f98593689044e52f/cancel
{"expected_lifecycle_generation":0,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"withdraw-1"}
<<< 200 OK
cache-control: no-store
content-length: 725
content-type: application/json
{"action":"cancel","operation":{"control_generation":3,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}}

>>> GET /v1/admin/tenant-deployment-operations
<<< 200 OK
cache-control: no-store
content-length: 3428
content-type: application/json
{"next_after":null,"operations":[{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"},{"control_generation":3,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"},{"control_generation":3,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"},{"control_generation":3,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}]}

>>> GET /v1/admin/tenant-deployment-operations?limit=1
<<< 200 OK
cache-control: no-store
content-length: 980
content-type: application/json
{"next_after":"v1..71b5b7d43410fc390627d7a003e49369","operations":[{"control_generation":3,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}]}

>>> GET /v1/admin/tenant-deployment-operations?after=v1..71b5b7d43410fc390627d7a003e49369&limit=2
<<< 200 OK
cache-control: no-store
content-length: 1879
content-type: application/json
{"next_after":"v1..a47052ca00b7322f8b628d69212d563e","operations":[{"control_generation":3,"created_unix_ms":<clock>,"desired":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"retire","lifecycle_generation":0,"next_step":"none: the operation ended","observed":{"cancellation_requested":true,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":true,"uncertain_steps":0},"operation_generation":1,"operation_id":"7645c515ca62d6c5f98593689044e52f","phase":"cancelled","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"},{"control_generation":3,"created_unix_ms":<clock>,"desired":{"expected_source_lineage":1,"expected_source_route":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","kind":"migrate","migration_profile":"36a1a78319c2385f3f9dc17b76e78ac2b7fc3365764cca66c619d64796c1b8f1","onboarding_policy":"4dbbfefac550d0c3d415a8f3877126cb4e2f24a12dd2198a813f91e53b9ae5fd","resources":[],"target_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711","tenant_id":"fedcba9876543210fedcba9876543210","verification_policy":"5f98aa27f1e4d5497878afea5bb69c469b791cc3a5e1052223760fde09a501ac"},"kind":"migrate","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"a47052ca00b7322f8b628d69212d563e","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}]}

>>> GET /v1/admin/tenant-deployment-operations?after=v1..a47052ca00b7322f8b628d69212d563e&limit=100
<<< 200 OK
cache-control: no-store
content-length: 705
content-type: application/json
{"next_after":null,"operations":[{"control_generation":3,"created_unix_ms":<clock>,"desired":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"},"kind":"set_readers","lifecycle_generation":0,"next_step":"nothing is reserved: only the plan-anchored actuator reserves, and cloud execution is blocked (OD-002)","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":false,"routed":true,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"e30a333b9604b60ca3a2ee64e758e920","phase":"accepted","receipt_digest":null,"tenant_id":"fedcba9876543210fedcba9876543210"}]}

>>> GET /v1/admin/tenant-deployment-operations?limit=0
<<< 400 Bad Request
cache-control: no-store
content-length: 92
content-type: application/json
{"error":{"code":"invalid_query","message":"limit must be a decimal integer from 1 to 100"}}

>>> GET /v1/admin/tenant-deployment-operations?limit=101
<<< 400 Bad Request
cache-control: no-store
content-length: 92
content-type: application/json
{"error":{"code":"invalid_query","message":"limit must be a decimal integer from 1 to 100"}}

>>> GET /v1/admin/tenant-deployment-operations?limit=many
<<< 400 Bad Request
cache-control: no-store
content-length: 92
content-type: application/json
{"error":{"code":"invalid_query","message":"limit must be a decimal integer from 1 to 100"}}

>>> GET /v1/admin/tenant-deployment-operations?colour=blue
<<< 400 Bad Request
cache-control: no-store
content-length: 71
content-type: application/json
{"error":{"code":"invalid_query","message":"invalid query parameters"}}

>>> GET /v1/admin/tenant-deployment-operations?after=zz
<<< 400 Bad Request
cache-control: no-store
content-length: 93
content-type: application/json
{"error":{"code":"invalid_query","message":"after must be an operation ID or opaque cursor"}}

"##;

const GOLDEN_REFUSALS: &str = r##"~~~ server without tenant deployments configured

>>> GET /v1/admin/tenant-deployment-operations
<<< 409 Conflict
cache-control: no-store
content-length: 117
content-type: application/json
{"error":{"code":"tenant_deployments_not_configured","message":"this server has no managed tenant deployment store"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 409 Conflict
cache-control: no-store
content-length: 117
content-type: application/json
{"error":{"code":"tenant_deployments_not_configured","message":"this server has no managed tenant deployment store"}}

~~~ configured server

>>> GET /v1/admin/tenant-deployment-operations
as: no authorization
<<< 401 Unauthorized
cache-control: no-store
content-length: 73
content-type: application/json
www-authenticate: Bearer
{"error":{"code":"unauthorized","message":"valid bearer token required"}}

>>> POST /v1/admin/tenant-deployments
as: no authorization
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 401 Unauthorized
cache-control: no-store
content-length: 73
content-type: application/json
www-authenticate: Bearer
{"error":{"code":"unauthorized","message":"valid bearer token required"}}

~~~ a read-only admin token is configured

>>> GET /v1/admin/tenant-deployment-operations
as: read-only token
<<< 403 Forbidden
cache-control: no-store
content-length: 64
content-type: application/json
{"error":{"code":"read_only","message":"admin access required"}}

>>> POST /v1/admin/tenant-deployments
as: read-only token
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 403 Forbidden
cache-control: no-store
content-length: 64
content-type: application/json
{"error":{"code":"read_only","message":"admin access required"}}

>>> POST /v1/admin/tenant-deployments
{"contents":"<2 retained inputs>","idempotency_key":"onboard-contoso","request":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":["archive-sas@3"],"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"}}
<<< 202 Accepted
cache-control: no-store
content-length: 943
content-type: application/json
{"duplicate":false,"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> GET /v1/admin/tenant-deployment-operations/not-an-operation
<<< 404 Not Found
cache-control: no-store
content-length: 70
content-type: application/json
{"error":{"code":"operation_not_found","message":"no such operation"}}

>>> GET /v1/admin/tenant-deployment-operations/00000000000000000000000000000000
<<< 404 Not Found
cache-control: no-store
content-length: 70
content-type: application/json
{"error":{"code":"operation_not_found","message":"no such operation"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/explode
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"explode-1"}
<<< 404 Not Found
cache-control: no-store
content-length: 90
content-type: application/json
{"error":{"code":"tenant_deployment_action_unknown","message":"no such operation action"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/resume
{"expected_lifecycle_generation":1,"expected_operation_generation":7,"expected_receipt":null,"idempotency_key":"resume-1"}
<<< 409 Conflict
cache-control: no-store
content-length: 122
content-type: application/json
{"error":{"code":"operation_generation_stale","message":"the operation changed since it was read; read its status again"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/rollback
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"rollback-1"}
<<< 409 Conflict
cache-control: no-store
content-length: 105
content-type: application/json
{"error":{"code":"transition_unavailable","message":"rollback needs migration orchestration (EPIC-006)"}}

>>> POST /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369/release
{"expected_lifecycle_generation":1,"expected_operation_generation":0,"expected_receipt":null,"idempotency_key":"release-1"}
<<< 422 Unprocessable Entity
cache-control: no-store
content-length: 115
content-type: application/json
{"error":{"code":"irreversible_ack_required","message":"release is irreversible and needs ack_irreversible: true"}}

>>> GET /v1/admin/tenant-deployment-operations/71b5b7d43410fc390627d7a003e49369
<<< 200 OK
cache-control: no-store
content-length: 925
content-type: application/json
{"operation":{"control_generation":2,"created_unix_ms":<clock>,"desired":{"initialization":"7dfbb5d891b98379b38283d7b5082a85e93bd543dd5e93344d9d800886a13e5f","kind":"create","max_vectors":1000,"name":"contoso","resources":["/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer"],"secret_versions":1,"writer_profile":"0645c7f1d37ff6c0c0eb0725117d4c2ea766b58f343713446103304696fde711"},"kind":"create","lifecycle_generation":1,"next_step":"cloud execution is blocked (OD-002); cancel to release the reservation","observed":{"cancellation_requested":false,"credential_delivery":null,"journal_steps":0,"release_pending":false,"reserved":true,"routed":false,"terminal":false,"uncertain_steps":0},"operation_generation":0,"operation_id":"71b5b7d43410fc390627d7a003e49369","phase":"reserved","receipt_digest":null,"tenant_id":"<tenant-1>"}}

>>> POST /v1/admin/tenant-deployments/fedcba9876543210fedcba9876543210/readers
{"idempotency_key":"mismatch-1","request":{"data_disposition":"retain","expected_receipt":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","kind":"retire","reason":"decommission","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 422 Unprocessable Entity
cache-control: no-store
content-length: 110
content-type: application/json
{"error":{"code":"operation_request_invalid","message":"the request kind or tenant does not match the route"}}

>>> POST /v1/admin/tenant-deployments/11111111111111111111111111111111/readers
{"idempotency_key":"mismatch-2","request":{"fleet":{"state":"absent"},"kind":"set_readers","tenant_id":"fedcba9876543210fedcba9876543210"}}
<<< 422 Unprocessable Entity
cache-control: no-store
content-length: 110
content-type: application/json
{"error":{"code":"operation_request_invalid","message":"the request kind or tenant does not match the route"}}

"##;
