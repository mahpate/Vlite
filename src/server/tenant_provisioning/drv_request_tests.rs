use super::*;
use crate::server::cloud_backup::{Blob, Cond, StoreError};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Write, path::Path, sync::Mutex};

#[derive(Default)]
struct State {
    objects: BTreeMap<String, (Vec<u8>, String)>,
    gets: Vec<(String, u64)>,
    puts: usize,
    get_error: Option<StoreError>,
    put_error: Option<StoreError>,
    readback: Option<Vec<u8>>,
    empty_etag: bool,
}

#[derive(Default)]
struct Memory(Mutex<State>);

impl Memory {
    fn evidence(bytes: Vec<u8>) -> Self {
        let memory = Self::default();
        memory.0.lock().unwrap().objects.insert(
            "evidence/requests/v1/d9/2.json".into(),
            (bytes, "\"request-etag\"".into()),
        );
        memory
    }
}

impl ObjectStore for Memory {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        let mut state = self.0.lock().unwrap();
        state.gets.push((name.into(), max));
        if let Some(error) = &state.get_error {
            return Err(error.clone());
        }
        let (bytes, etag) = state.objects.get(name).ok_or(StoreError::NotFound)?;
        let bytes = state.readback.as_ref().unwrap_or(bytes);
        if bytes.len() as u64 > max {
            return Err(StoreError::TooLarge);
        }
        Ok(Blob {
            bytes: bytes.clone(),
            etag: if state.empty_etag {
                String::new()
            } else {
                etag.clone()
            },
        })
    }

    fn download(&self, _name: &str, _out: &mut dyn Write, _max: u64) -> Result<u64, StoreError> {
        panic!("request reader must use bounded get")
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        assert!(matches!(cond, Cond::Create));
        let mut state = self.0.lock().unwrap();
        state.puts += 1;
        if let Some(error) = &state.put_error {
            return Err(error.clone());
        }
        if state.objects.contains_key(name) {
            return Err(StoreError::Conflict);
        }
        let etag = "\"marker-etag\"".to_string();
        state
            .objects
            .insert(name.into(), (bytes.to_vec(), etag.clone()));
        Ok(etag)
    }

    fn put_file(&self, _name: &str, _path: &Path, _cond: Cond<'_>) -> Result<String, StoreError> {
        panic!("request consumption must use put")
    }

    fn delete(&self, _name: &str) -> Result<(), StoreError> {
        panic!("request consumption must not delete")
    }

    fn list(&self, _prefix: &str) -> Result<Vec<String>, StoreError> {
        panic!("fixed request locators must not list")
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Values {
    payload: Value,
}

fn binding() -> TaggedDigest {
    TaggedDigest {
        algorithm: "sha256".into(),
        domain: "vlite.s8-c4-binding/1".into(),
        value: "a".repeat(64),
    }
}

fn expected(binding: &TaggedDigest) -> Expected<'_> {
    Expected {
        run_id: "run-1",
        tenant_id: "tenant-1",
        binding_digest: binding,
        step: "d9",
        n: 2,
    }
}

fn envelope() -> Value {
    json!({
        "schema": "vlite.s8-drv-request/1",
        "run_id": "run-1",
        "tenant_id": "tenant-1",
        "binding_digest": binding(),
        "step": "d9",
        "n": 2,
        "values": {"payload": {"count": 1, "items": ["ok"]}}
    })
}

fn bytes() -> Vec<u8> {
    serde_json::to_vec(&envelope()).unwrap()
}

fn read_bytes(bytes: Vec<u8>) -> Result<Request<Values>, ApiError> {
    read(&Memory::evidence(bytes), "evidence/", &expected(&binding()))
}

fn request() -> Request<Values> {
    read_bytes(bytes()).unwrap()
}

fn assert_error<T>(result: Result<T, ApiError>, status: StatusCode, code: &str, check: &str) {
    let error = match result {
        Ok(_) => panic!("expected {code}: {check}"),
        Err(error) => error,
    };
    assert_eq!(error.status, status);
    assert_eq!(error.code, code);
    assert!(error.message.starts_with("DD-009 W6 request "));
    assert!(error.message.contains(check), "{}", error.message);
}

fn invalid(bytes: Vec<u8>) {
    assert_error(
        read_bytes(bytes),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "d9/2:",
    );
}

#[test]
fn valid_read_and_consume() {
    let evidence = Memory::evidence(bytes());
    let request: Request<Values> = read(&evidence, "evidence/", &expected(&binding())).unwrap();
    assert_eq!(request.run_id, "run-1");
    assert_eq!(request.tenant_id, "tenant-1");
    assert_eq!(request.binding_digest, binding());
    assert_eq!(request.step, "d9");
    assert_eq!(request.n, 2);
    assert_eq!(request.values.payload, envelope()["values"]["payload"]);
    assert_eq!(request.raw_sha256, format!("{:x}", Sha256::digest(bytes())));
    assert_eq!(request.etag, "\"request-etag\"");
    assert_eq!(
        evidence.0.lock().unwrap().gets,
        [("evidence/requests/v1/d9/2.json".into(), 65_536)]
    );

    let operations = Memory::default();
    let consumed = consume(&operations, "operations/", &request).unwrap();
    assert_eq!(consumed.name, "operations/requests/v1/consumed/d9/2.json");
    assert_eq!(consumed.etag, "\"marker-etag\"");
    let state = operations.0.lock().unwrap();
    assert_eq!(state.puts, 1);
    assert_eq!(state.gets, [(consumed.name.clone(), 4096)]);
    assert_eq!(
        state.objects[&consumed.name].0,
        format!(
            "{{\"n\":2,\"request_sha256\":\"{}\",\"schema\":\"vlite.s8-drv-request-consumed/1\",\"step\":\"d9\"}}",
            request.raw_sha256
        ).into_bytes()
    );
}

#[test]
fn trusted_envelope_fields_must_match() {
    for (field, value) in [
        ("run_id", json!("other-run")),
        ("tenant_id", json!("other-tenant")),
        ("step", json!("xfer")),
        ("n", json!(3)),
    ] {
        let mut envelope = envelope();
        envelope[field] = value;
        assert_error(
            read_bytes(serde_json::to_vec(&envelope).unwrap()),
            StatusCode::CONFLICT,
            "drv_request_mismatch",
            field,
        );
    }
}

#[test]
fn every_binding_digest_subfield_must_match() {
    for (field, value) in [
        ("algorithm", "sha512".to_string()),
        ("domain", "other-domain".to_string()),
        ("value", "b".repeat(64)),
    ] {
        let mut envelope = envelope();
        envelope["binding_digest"][field] = json!(value);
        assert_error(
            read_bytes(serde_json::to_vec(&envelope).unwrap()),
            StatusCode::CONFLICT,
            "drv_request_mismatch",
            "binding_digest",
        );
    }
}

#[test]
fn schema_is_closed() {
    let mut envelope = envelope();
    envelope["schema"] = json!("vlite.s8-drv-request/2");
    invalid(serde_json::to_vec(&envelope).unwrap());
}

#[test]
fn noncanonical_encodings_are_refused() {
    let raw = String::from_utf8(bytes()).unwrap();
    for raw in [
        format!(" {raw}"),
        raw.replacen('{', "{ ", 1),
        format!("\u{feff}{raw}"),
        format!("{raw}\n"),
        raw.replacen("\"n\":2,", "", 1)
            .replacen('{', "{\"n\":2,", 1),
        raw.replace("\"count\":1", "\"count\":1.0"),
        raw.replace("\"ok\"", "\"\\u006fk\""),
        raw.replacen("\"n\":2", "\"n\":2,\"n\":2", 1),
    ] {
        invalid(raw.into_bytes());
    }
}

#[test]
fn restricted_profile_is_enforced() {
    for payload in [
        json!(true),
        json!(false),
        Value::Null,
        json!(1.5),
        json!(-1),
        json!(9_007_199_254_740_992_u64),
        json!("\n"),
        json!("\u{7f}"),
        json!("non-ASCII: \u{e9}"),
        json!("x".repeat(4097)),
        json!({"nested": [true]}),
        json!({"\n": "bad key"}),
    ] {
        let mut envelope = envelope();
        envelope["values"]["payload"] = payload;
        invalid(serde_json::to_vec(&envelope).unwrap());
    }
}

#[test]
fn restricted_profile_boundaries_are_accepted() {
    for payload in [
        json!(9_007_199_254_740_991_u64),
        json!(0),
        json!("x".repeat(4096)),
        json!([" ~", [], {}]),
    ] {
        let mut envelope = envelope();
        envelope["values"]["payload"] = payload;
        read_bytes(serde_json::to_vec(&envelope).unwrap()).unwrap();
    }
}

#[test]
fn unknown_fields_and_missing_fields_are_refused() {
    let mut extra = envelope();
    extra["extra"] = json!("refuse");
    invalid(serde_json::to_vec(&extra).unwrap());
    let mut extra = envelope();
    extra["values"]["extra"] = json!("refuse");
    invalid(serde_json::to_vec(&extra).unwrap());
    let mut extra = envelope();
    extra["binding_digest"]["extra"] = json!("refuse");
    invalid(serde_json::to_vec(&extra).unwrap());
    for field in [
        "schema",
        "run_id",
        "tenant_id",
        "binding_digest",
        "step",
        "n",
        "values",
    ] {
        let mut missing = envelope();
        missing.as_object_mut().unwrap().remove(field);
        invalid(serde_json::to_vec(&missing).unwrap());
    }
}

#[test]
fn oversized_request_is_refused() {
    invalid(vec![b' '; 65_537]);
}

fn store_outcomes() -> [(StoreError, StatusCode, &'static str); 5] {
    [
        (
            StoreError::NotFound,
            StatusCode::CONFLICT,
            "drv_request_missing",
        ),
        (
            StoreError::TooLarge,
            StatusCode::CONFLICT,
            "drv_request_invalid",
        ),
        (
            StoreError::Conflict,
            StatusCode::CONFLICT,
            "drv_request_invalid",
        ),
        (
            StoreError::Unknown("timeout".into()),
            StatusCode::SERVICE_UNAVAILABLE,
            "drv_request_unavailable",
        ),
        (
            StoreError::Failed("denied".into()),
            StatusCode::SERVICE_UNAVAILABLE,
            "drv_request_unavailable",
        ),
    ]
}

#[test]
fn read_store_outcomes_are_mapped() {
    for (error, status, code) in store_outcomes() {
        let evidence = Memory::default();
        evidence.0.lock().unwrap().get_error = Some(error);
        assert_error(
            read::<Values>(&evidence, "evidence/", &expected(&binding())),
            status,
            code,
            "d9/2:",
        );
    }
}

#[test]
fn empty_request_etag_is_refused() {
    let evidence = Memory::evidence(bytes());
    evidence.0.lock().unwrap().empty_etag = true;
    assert_error(
        read::<Values>(&evidence, "evidence/", &expected(&binding())),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "d9/2:",
    );
}

#[test]
fn locators_are_closed_and_single_digit() {
    for step in STEPS {
        for n in 0..=9 {
            assert_eq!(
                locator(step, n).unwrap(),
                format!("requests/v1/{step}/{n}.json")
            );
        }
    }
    for (step, n) in [
        ("", 0),
        ("unknown", 0),
        ("../d9", 0),
        ("d9", 10),
        ("work", u64::MAX),
    ] {
        assert_error(
            locator(step, n),
            StatusCode::CONFLICT,
            "drv_request_invalid",
            &format!("{step}/{n}:"),
        );
    }
}

#[test]
fn prefixes_must_be_empty_or_slash_terminated() {
    let evidence = Memory::evidence(bytes());
    assert_error(
        read::<Values>(&evidence, "evidence", &expected(&binding())),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "prefix",
    );
    assert!(evidence.0.lock().unwrap().gets.is_empty());
    let operations = Memory::default();
    assert_error(
        consume(&operations, "operations", &request()),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "prefix",
    );
    assert_eq!(operations.0.lock().unwrap().puts, 0);
}

#[test]
fn empty_prefixes_work() {
    let evidence = Memory::default();
    evidence
        .0
        .lock()
        .unwrap()
        .objects
        .insert("requests/v1/d9/2.json".into(), (bytes(), "\"etag\"".into()));
    let request: Request<Values> = read(&evidence, "", &expected(&binding())).unwrap();
    let consumed = consume(&Memory::default(), "", &request).unwrap();
    assert_eq!(consumed.name, "requests/v1/consumed/d9/2.json");
}

#[test]
fn second_consume_is_refused_even_for_identical_bytes() {
    let request = request();
    let operations = Memory::default();
    consume(&operations, "", &request).unwrap();
    assert_error(
        consume(&operations, "", &request),
        StatusCode::CONFLICT,
        "drv_request_consumed",
        "d9/2:",
    );
    assert_eq!(operations.0.lock().unwrap().puts, 2);
}

#[test]
fn consume_put_errors_never_retry() {
    for (error, _, _) in store_outcomes() {
        let conflict = error == StoreError::Conflict;
        let request = request();
        let operations = Memory::default();
        operations.0.lock().unwrap().put_error = Some(error);
        assert_error(
            consume(&operations, "", &request),
            if conflict {
                StatusCode::CONFLICT
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            },
            if conflict {
                "drv_request_consumed"
            } else {
                "drv_request_unavailable"
            },
            "d9/2:",
        );
        let state = operations.0.lock().unwrap();
        assert_eq!(state.puts, 1);
        assert!(state.gets.is_empty());
    }
}

#[test]
fn marker_readback_mismatch_is_refused() {
    let operations = Memory::default();
    operations.0.lock().unwrap().readback = Some(b"{}".to_vec());
    assert_error(
        consume(&operations, "", &request()),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "d9/2:",
    );
    assert_eq!(operations.0.lock().unwrap().puts, 1);
}

#[test]
fn marker_readback_empty_etag_is_refused() {
    let operations = Memory::default();
    operations.0.lock().unwrap().empty_etag = true;
    assert_error(
        consume(&operations, "", &request()),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "d9/2:",
    );
}

#[test]
fn marker_readback_store_errors_are_mapped_without_retry() {
    for (error, _, _) in store_outcomes() {
        let unavailable = matches!(error, StoreError::Unknown(_) | StoreError::Failed(_));
        let operations = Memory::default();
        operations.0.lock().unwrap().get_error = Some(error);
        assert_error(
            consume(&operations, "", &request()),
            if unavailable {
                StatusCode::SERVICE_UNAVAILABLE
            } else {
                StatusCode::CONFLICT
            },
            if unavailable {
                "drv_request_unavailable"
            } else {
                "drv_request_invalid"
            },
            "d9/2:",
        );
        assert_eq!(operations.0.lock().unwrap().puts, 1);
    }
}
