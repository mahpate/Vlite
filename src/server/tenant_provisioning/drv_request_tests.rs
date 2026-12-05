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
    ignore_bound: bool,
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
        if !state.ignore_bound && bytes.len() as u64 > max {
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

impl StepValues for Values {
    const STEPS: &'static [&'static str] = &["d9"];

    fn check(&self) -> Result<(), &'static str> {
        Ok(())
    }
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
        run_id: Some("0123456789ab"),
        tenant_id: "0123456789abcdef0123456789abcdef",
        binding_digest: Some(binding),
        step: "d9",
        n: 2,
    }
}

fn envelope() -> Value {
    json!({
        "schema": "vlite.s8-drv-request/1",
        "run_id": "0123456789ab",
        "tenant_id": "0123456789abcdef0123456789abcdef",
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
    let evidence = Memory::evidence(bytes);
    assert_error(
        read::<Values>(&evidence, "evidence/", &expected(&binding())),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "d9/2:",
    );
    assert_eq!(evidence.0.lock().unwrap().puts, 0);
}

#[test]
fn valid_read_and_consume() {
    let evidence = Memory::evidence(bytes());
    let request: Request<Values> = read(&evidence, "evidence/", &expected(&binding())).unwrap();
    assert_eq!(request.run_id, "0123456789ab");
    assert_eq!(request.tenant_id, "0123456789abcdef0123456789abcdef");
    assert_eq!(request.binding_digest, binding());
    assert_eq!(request.step, "d9");
    assert_eq!(request.n, 2);
    assert_eq!(request.values.payload, envelope()["values"]["payload"]);
    assert_eq!(request.raw_sha256, format!("{:x}", Sha256::digest(bytes())));
    assert_eq!(request.etag, "\"request-etag\"");
    assert_eq!(
        evidence.0.lock().unwrap().gets,
        [("evidence/requests/v1/d9/2.json".into(), 16_384)]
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
        ("run_id", json!("abcdef012345")),
        ("tenant_id", json!("fedcba9876543210fedcba9876543210")),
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
            if field == "value" {
                "drv_request_mismatch"
            } else {
                "drv_request_invalid"
            },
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
    let mut envelope = envelope();
    envelope["values"]["payload"] =
        json!(["x".repeat(4096), "x".repeat(4096), "x".repeat(4096), ""]);
    let short = serde_json::to_vec(&envelope).unwrap().len();
    envelope["values"]["payload"][3] = json!("x".repeat(16_385 - short));
    let bytes = serde_json::to_vec(&envelope).unwrap();
    assert_eq!(bytes.len(), 16_385);
    invalid(bytes);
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

const TENANT: &str = "0123456789abcdef0123456789abcdef";
const OPERATION: &str = "fedcba9876543210fedcba9876543210";

fn reference(pattern: &str, byte_length: u64) -> ArtifactRef {
    let raw_sha256 = pattern.repeat(32);
    ArtifactRef {
        name: format!("objects/{raw_sha256}"),
        raw_sha256,
        byte_length,
        media_type: "application/json".into(),
        retention_revision: "0x8DD0000000000001".into(),
    }
}

fn d9_values() -> D9Values {
    D9Values {
        c4_packet: reference("c4", 2048),
        candidate: reference("ca", 16384),
        expected_candidate_digest: TaggedDigest {
            algorithm: "sha256".into(),
            domain: "vlite.dd009-d9-candidate/1".into(),
            value: "cd".repeat(32),
        },
        idempotency_key: "1d".repeat(32),
    }
}

fn suffix_values() -> SuffixValues {
    SuffixValues {
        operation_id: OPERATION.into(),
        suffix_attempt: format!("worker-{TENANT}"),
        suffix_fence: 2,
        campaign_binding: reference("bd", 4096),
        c4_foundation: reference("f0", 8192),
        c4_live: reference("1e", 2048),
        successor_route: reference("5e", 512),
    }
}

fn fixture<V: Serialize>(step: &str, values: V) -> Envelope<V> {
    Envelope {
        schema: "vlite.s8-drv-request/1".into(),
        run_id: "0123456789ab".into(),
        tenant_id: TENANT.into(),
        binding_digest: TaggedDigest {
            value: "b1".repeat(32),
            ..binding()
        },
        step: step.into(),
        n: 0,
        values,
    }
}

fn fixture_json(step: &str) -> Value {
    match step {
        "d9" => serde_json::to_value(fixture(step, d9_values())).unwrap(),
        "xfer" => serde_json::to_value(fixture(
            step,
            XferValues {
                request: reference("7e", 1024),
            },
        ))
        .unwrap(),
        "work" | "stage" => serde_json::to_value(fixture(
            step,
            OperationValues {
                operation_id: OPERATION.into(),
            },
        ))
        .unwrap(),
        "suffix" => serde_json::to_value(fixture(step, suffix_values())).unwrap(),
        _ => panic!("unknown fixture step"),
    }
}

fn fixture_store(step: &str, bytes: Vec<u8>) -> Memory {
    let store = Memory::default();
    store.0.lock().unwrap().objects.insert(
        format!("ev/requests/v1/{step}/0.json"),
        (bytes, "\"etag\"".into()),
    );
    store
}

fn form_expected(step: &str) -> Expected<'_> {
    Expected {
        run_id: None,
        tenant_id: TENANT,
        binding_digest: None,
        step,
        n: 0,
    }
}

fn read_step(store: &Memory, step: &str) -> Result<(), ApiError> {
    let expected = form_expected(step);
    match step {
        "d9" => read::<D9Values>(store, "ev/", &expected).map(|_| ()),
        "xfer" => read::<XferValues>(store, "ev/", &expected).map(|_| ()),
        "work" | "stage" => read::<OperationValues>(store, "ev/", &expected).map(|_| ()),
        "suffix" => read::<SuffixValues>(store, "ev/", &expected).map(|_| ()),
        _ => panic!("unknown step"),
    }
}

fn refused_raw(step: &str, bytes: Vec<u8>, code: &str, field: &str) {
    let store = fixture_store(step, bytes);
    assert_error(read_step(&store, step), StatusCode::CONFLICT, code, field);
    assert_eq!(store.0.lock().unwrap().puts, 0);
}

fn refused(step: &str, value: &Value, field: &str) {
    refused_raw(
        step,
        serde_json::to_vec(value).unwrap(),
        "drv_request_invalid",
        field,
    );
}

fn coord_golden<V: StepValues>(step: &str, values: V, line: &str, len: usize, sha: &str) {
    let envelope = fixture(step, values);
    let encoded = canonical(&envelope).unwrap();
    assert_eq!(encoded, line.as_bytes(), "{step} bytes");
    assert_eq!(encoded.len(), len, "{step} length");
    assert_eq!(
        format!("{:x}", Sha256::digest(&encoded)),
        sha,
        "{step} sha256"
    );
    let memory = fixture_store(step, encoded);
    let anchored = matches!(step, "d9" | "suffix");
    let request = read::<V>(
        &memory,
        "ev/",
        &Expected {
            run_id: anchored.then_some(envelope.run_id.as_str()),
            binding_digest: anchored.then_some(&envelope.binding_digest),
            ..form_expected(step)
        },
    )
    .unwrap_or_else(|e| panic!("{step}: {}", e.message));
    assert_eq!(request.raw_sha256, sha, "{step}");
    assert_eq!(request.run_id, envelope.run_id);
    assert_eq!(request.tenant_id, TENANT);
    assert_eq!(request.binding_digest, envelope.binding_digest);
    assert_eq!(request.etag, "\"etag\"");
    assert_eq!(
        memory.0.lock().unwrap().gets,
        [(format!("ev/requests/v1/{step}/0.json"), 16_384)]
    );
    assert_eq!(memory.0.lock().unwrap().puts, 0);
}

// Coordinator's acceptance-only cases, extended to encode all six frozen vectors.
#[test]
fn coordinator_golden_vectors_are_accepted_byte_for_byte() {
    let mut lines = include_str!(
            "../../../docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-d9-v1-values-vectors.txt"
        )
        .lines();
    let mut count = 0;
    while let Some(header) = lines.next() {
        let Some(header) = header.strip_prefix("## ") else {
            continue;
        };
        let (label, metadata) = header.split_once(": ").unwrap();
        let (length, sha) = metadata.split_once(" bytes, sha256 ").unwrap();
        let length = length.parse::<usize>().unwrap();
        let line = lines.next().unwrap();
        match label {
            "d9" => coord_golden("d9", d9_values(), line, length, sha),
            "work" | "stage" => coord_golden(
                label,
                OperationValues {
                    operation_id: OPERATION.into(),
                },
                line,
                length,
                sha,
            ),
            "suffix" => coord_golden("suffix", suffix_values(), line, length, sha),
            "xfer" | "xfer, quoted ETag (escaping)" => {
                let mut request = reference("7e", 1024);
                if label != "xfer" {
                    request.retention_revision = "\"0x8DD0000000000001\"".into();
                }
                coord_golden("xfer", XferValues { request }, line, length, sha);
            }
            _ => panic!("unrecognized frozen vector {label}"),
        }
        count += 1;
    }
    assert_eq!(count, 6);
}

#[test]
fn envelope_forms_are_unconditional_without_trusted_run_or_binding() {
    for (field, values) in [
        (
            "run_id",
            vec![json!("ABCDEF012345"), json!(""), json!("0".repeat(13))],
        ),
        (
            "tenant_id",
            vec![
                json!(TENANT.to_uppercase()),
                json!(""),
                json!("0".repeat(33)),
            ],
        ),
        ("step", vec![json!("unknown"), json!("")]),
        ("n", vec![json!(10), json!(-1), json!("0")]),
    ] {
        for value in values {
            let mut envelope = fixture_json("work");
            envelope[field] = value;
            refused("work", &envelope, field);
        }
    }
    for (field, value) in [
        ("algorithm", json!("sha512")),
        ("domain", json!("wrong-domain")),
        ("value", json!("B1".repeat(32))),
        ("value", json!("b1".repeat(31))),
    ] {
        let mut envelope = fixture_json("work");
        envelope["binding_digest"][field] = value;
        refused("work", &envelope, "binding_digest");
    }
}

#[test]
fn optional_anchors_accept_well_formed_untrusted_values() {
    for step in ["xfer", "stage", "work"] {
        let mut envelope = fixture_json(step);
        envelope["run_id"] = json!("abcdef012345");
        envelope["binding_digest"]["value"] = json!("ff".repeat(32));
        let store = fixture_store(step, serde_json::to_vec(&envelope).unwrap());
        read_step(&store, step).unwrap();
        assert_eq!(store.0.lock().unwrap().puts, 0);
    }
}

#[test]
fn step_to_values_type_pairing_cannot_be_bypassed() {
    let envelope = fixture("work", d9_values());
    let store = fixture_store("work", canonical(&envelope).unwrap());
    assert_error(
        read::<D9Values>(&store, "ev/", &form_expected("work")),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "step",
    );
    assert_eq!(store.0.lock().unwrap().puts, 0);
    for step in ["d9", "xfer", "suffix"] {
        let store = fixture_store(
            step,
            canonical(&fixture(
                step,
                OperationValues {
                    operation_id: OPERATION.into(),
                },
            ))
            .unwrap(),
        );
        assert_error(
            read::<OperationValues>(&store, "ev/", &form_expected(step)),
            StatusCode::CONFLICT,
            "drv_request_invalid",
            "step",
        );
        assert_eq!(store.0.lock().unwrap().puts, 0);
    }
}

#[test]
fn negative_whitespace_bom_and_trailing_lf() {
    let raw = serde_json::to_string(&fixture_json("work")).unwrap();
    for raw in [
        format!(" {raw}"),
        format!("\u{feff}{raw}"),
        format!("{raw}\n"),
    ] {
        refused_raw("work", raw.into_bytes(), "drv_request_invalid", "");
    }
}

#[test]
fn negative_reordered_keys() {
    let raw = serde_json::to_string(&fixture_json("work")).unwrap();
    refused_raw(
        "work",
        raw.replacen("\"n\":0,", "", 1)
            .replacen('{', "{\"n\":0,", 1)
            .into_bytes(),
        "drv_request_invalid",
        "",
    );
}

#[test]
fn negative_unknown_keys_at_every_level() {
    for step in ["d9", "xfer", "stage", "work", "suffix"] {
        for pointer in ["", "/values", "/binding_digest"] {
            let mut envelope = fixture_json(step);
            envelope.pointer_mut(pointer).unwrap()["unknown"] = json!("secret");
            refused(step, &envelope, "");
        }
    }
    for (step, field) in [
        ("d9", "candidate"),
        ("xfer", "request"),
        ("suffix", "successor_route"),
    ] {
        let mut envelope = fixture_json(step);
        envelope["values"][field]["unknown"] = json!("secret");
        refused(step, &envelope, "");
    }
}

#[test]
fn negative_duplicate_keys_at_every_level() {
    let raw = serde_json::to_string(&fixture_json("d9")).unwrap();
    for (from, to) in [
        ("\"n\":0", "\"n\":0,\"n\":0"),
        (
            "\"byte_length\":2048",
            "\"byte_length\":2048,\"byte_length\":2048",
        ),
        (
            "\"algorithm\":\"sha256\"",
            "\"algorithm\":\"sha256\",\"algorithm\":\"sha256\"",
        ),
        (
            "\"idempotency_key\":",
            "\"candidate\":{},\"idempotency_key\":",
        ),
    ] {
        assert!(raw.contains(from));
        refused_raw(
            "d9",
            raw.replacen(from, to, 1).into_bytes(),
            "drv_request_invalid",
            "",
        );
    }
}

#[test]
fn negative_n_must_be_one_unsigned_digit() {
    for n in [json!(10), json!(-1), json!("0"), json!(0.0)] {
        let mut envelope = fixture_json("work");
        envelope["n"] = n;
        refused("work", &envelope, "");
    }
}

#[test]
fn negative_step_must_match_verb() {
    let mut envelope = fixture_json("work");
    envelope["step"] = json!("stage");
    refused_raw(
        "work",
        serde_json::to_vec(&envelope).unwrap(),
        "drv_request_mismatch",
        "step",
    );
}

#[test]
fn negative_boolean_or_null_anywhere() {
    for pointer in [
        "/n",
        "/run_id",
        "/values/operation_id",
        "/binding_digest/value",
    ] {
        for value in [json!(true), Value::Null] {
            let mut envelope = fixture_json("work");
            *envelope.pointer_mut(pointer).unwrap() = value;
            refused("work", &envelope, "");
        }
    }
}

#[test]
fn negative_each_required_field_missing() {
    fn remove_each(step: &str, envelope: &Value, pointer: &str) {
        for field in envelope
            .pointer(pointer)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
        {
            let mut missing = envelope.clone();
            missing
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            refused(step, &missing, "");
        }
    }
    for step in ["d9", "xfer", "stage", "work", "suffix"] {
        let envelope = fixture_json(step);
        for pointer in ["", "/values", "/binding_digest"] {
            remove_each(step, &envelope, pointer);
        }
        for (field, value) in envelope["values"].as_object().unwrap() {
            if value.is_object() {
                remove_each(step, &envelope, &format!("/values/{field}"));
            }
        }
    }
}

#[test]
fn negative_nonprofile_strings() {
    for value in ["x".repeat(4097), "\u{e9}".into(), "\u{1f}".into()] {
        let mut envelope = fixture_json("xfer");
        envelope["values"]["request"]["retention_revision"] = json!(value);
        refused("xfer", &envelope, "request has invalid form");
    }
}

#[test]
fn negative_uppercase_hex_identifiers() {
    for pointer in ["/run_id", "/tenant_id", "/values/operation_id"] {
        let mut envelope = fixture_json("work");
        let value = envelope
            .pointer(pointer)
            .unwrap()
            .as_str()
            .unwrap()
            .to_uppercase();
        *envelope.pointer_mut(pointer).unwrap() = json!(value);
        refused("work", &envelope, pointer.rsplit('/').next().unwrap());
    }
}

#[test]
fn negative_digest_domains() {
    for pointer in [
        "/binding_digest/domain",
        "/values/expected_candidate_digest/domain",
    ] {
        let mut envelope = fixture_json("d9");
        *envelope.pointer_mut(pointer).unwrap() = json!("wrong-domain");
        refused(
            "d9",
            &envelope,
            if pointer.starts_with("/values") {
                "expected_candidate_digest"
            } else {
                "binding_digest"
            },
        );
    }
}

#[test]
fn negative_suffix_fence_zero_and_out_of_range() {
    for fence in [0, MAX_SAFE_UINT + 1] {
        let mut envelope = fixture_json("suffix");
        envelope["values"]["suffix_fence"] = json!(fence);
        refused("suffix", &envelope, "suffix_fence");
    }
}

#[test]
fn negative_artifact_content_address_and_lengths() {
    for (field, value) in [
        ("name", json!(format!("objects/{}", "00".repeat(32)))),
        ("raw_sha256", json!("CA".repeat(32))),
        ("byte_length", json!(0)),
        ("byte_length", json!(1_048_577)),
        ("media_type", json!("text/plain")),
        ("retention_revision", json!("")),
    ] {
        let mut envelope = fixture_json("d9");
        envelope["values"]["candidate"][field] = value;
        refused("d9", &envelope, "candidate");
    }
}

#[test]
fn negative_successor_route_over_16_kib() {
    let mut envelope = fixture_json("suffix");
    envelope["values"]["successor_route"]["byte_length"] = json!(16_385);
    refused("suffix", &envelope, "successor_route");
}

#[test]
fn negative_envelope_over_16_kib_with_otherwise_valid_closed_values() {
    let mut values = suffix_values();
    values.campaign_binding.retention_revision = "x".repeat(4096);
    values.c4_foundation.retention_revision = "x".repeat(4096);
    values.c4_live.retention_revision = "x".repeat(4096);
    let mut envelope = fixture("suffix", values);
    let base_length = serde_json::to_vec(&serde_json::to_value(&envelope).unwrap())
        .unwrap()
        .len();
    envelope
        .values
        .successor_route
        .retention_revision
        .push_str(&"x".repeat(16_384 - base_length));
    envelope.values.check().unwrap();
    let boundary = canonical(&envelope).unwrap();
    assert_eq!(boundary.len(), 16_384);
    read_step(&fixture_store("suffix", boundary), "suffix").unwrap();
    envelope.values.successor_route.retention_revision.push('x');
    let oversized = serde_json::to_vec(&serde_json::to_value(&envelope).unwrap()).unwrap();
    assert_eq!(oversized.len(), 16_385);
    assert!(envelope.values.successor_route.retention_revision.len() <= 4096);
    refused_raw("suffix", oversized, "drv_request_invalid", "");
}

#[test]
fn negative_d9_idempotency_key_form() {
    // Equality with acceptance_key(candidate.binding) is d9_accept's read-only anchor.
    for key in ["1D".repeat(32), "1d".repeat(31), "../untrusted".into()] {
        let mut envelope = fixture_json("d9");
        envelope["values"]["idempotency_key"] = json!(key);
        refused("d9", &envelope, "idempotency_key");
    }
}

#[test]
fn additional_per_step_forms_and_boundaries() {
    for value in ["", "bad/attempt", " ", &"x".repeat(129)] {
        let mut envelope = fixture_json("suffix");
        envelope["values"]["suffix_attempt"] = json!(value);
        refused("suffix", &envelope, "suffix_attempt");
    }
    for (field, value) in [
        ("algorithm", json!("sha512")),
        ("value", json!("CD".repeat(32))),
        ("value", json!("cd".repeat(31))),
    ] {
        let mut envelope = fixture_json("d9");
        envelope["values"]["expected_candidate_digest"][field] = value;
        refused("d9", &envelope, "expected_candidate_digest");
    }
    for step in ["work", "stage", "suffix"] {
        let mut envelope = fixture_json(step);
        envelope["values"]["operation_id"] = json!("0".repeat(31));
        refused(step, &envelope, "operation_id");
    }
    let mut envelope = fixture_json("suffix");
    envelope["values"]["suffix_attempt"] = json!("A-z_0.9-");
    envelope["values"]["suffix_fence"] = json!(MAX_SAFE_UINT);
    envelope["values"]["successor_route"]["byte_length"] = json!(16_384);
    envelope["values"]["campaign_binding"]["byte_length"] = json!(1_048_576);
    read_step(
        &fixture_store("suffix", serde_json::to_vec(&envelope).unwrap()),
        "suffix",
    )
    .unwrap();
}

#[test]
fn malformed_values_name_the_field_without_echoing_input() {
    for (step, field) in [
        ("d9", "candidate"),
        ("d9", "c4_packet"),
        ("d9", "expected_candidate_digest"),
        ("d9", "idempotency_key"),
        ("xfer", "request"),
        ("work", "operation_id"),
        ("stage", "operation_id"),
        ("suffix", "operation_id"),
        ("suffix", "suffix_attempt"),
        ("suffix", "suffix_fence"),
        ("suffix", "campaign_binding"),
        ("suffix", "c4_foundation"),
        ("suffix", "c4_live"),
        ("suffix", "successor_route"),
    ] {
        for malformed in [json!({"secret": "must-not-echo"}), Value::Null] {
            let mut envelope = fixture_json(step);
            envelope["values"][field] = malformed;
            let store = fixture_store(step, serde_json::to_vec(&envelope).unwrap());
            let error = read_step(&store, step).unwrap_err();
            assert_eq!(error.code, "drv_request_invalid");
            assert!(
                error.message.contains(&format!("{field} has invalid form")),
                "{}",
                error.message
            );
            assert!(!error.message.contains("must-not-echo"));
            assert_eq!(store.0.lock().unwrap().puts, 0);
        }
        let mut envelope = fixture_json(step);
        envelope["values"].as_object_mut().unwrap().remove(field);
        refused(step, &envelope, field);
    }
}

fn retained_artifact() -> (Memory, ArtifactRef, Vec<u8>) {
    retained_artifact_of(b"{\"retained\":1}".to_vec())
}

fn retained_artifact_of(bytes: Vec<u8>) -> (Memory, ArtifactRef, Vec<u8>) {
    let raw_sha256 = format!("{:x}", Sha256::digest(&bytes));
    let reference = ArtifactRef {
        name: format!("objects/{raw_sha256}"),
        raw_sha256,
        byte_length: bytes.len() as u64,
        ..reference("00", 1)
    };
    let store = Memory::default();
    store.0.lock().unwrap().objects.insert(
        format!("ev/{}", reference.name),
        (bytes.clone(), reference.retention_revision.clone()),
    );
    (store, reference, bytes)
}

/// P5 (the coordinator's ruling on PE's clamp): the reader's own `max`
/// bounds it, not the request fields' 1 MiB. The S7 log's 64 MiB bound
/// reads an artifact of 1 MiB + 1 with one bounded GET; at 1 MiB the same
/// reference refuses before any read.
#[test]
fn artifact_reader_reads_up_to_its_own_bound() {
    let (store, reference, bytes) = retained_artifact_of(vec![b'x'; 1_048_577]);
    assert_eq!(
        read_artifact(&store, "ev/", "log", &reference, 64 * 1_048_576).unwrap(),
        bytes
    );
    assert_error(
        read_artifact(&store, "ev/", "log", &reference, 1_048_576),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "log",
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.gets,
        [(format!("ev/{}", reference.name), reference.byte_length)]
    );
    assert_eq!(state.puts, 0);
}

#[test]
fn artifact_reader_checks_exact_retained_bytes_with_one_bounded_get() {
    let (store, reference, bytes) = retained_artifact();
    assert_eq!(
        read_artifact(&store, "ev/", "candidate", &reference, 1_048_576).unwrap(),
        bytes
    );
    let state = store.0.lock().unwrap();
    assert_eq!(
        state.gets,
        [(format!("ev/{}", reference.name), reference.byte_length)]
    );
    assert_eq!(state.puts, 0);
}

#[test]
fn artifact_reader_rejects_bad_forms_before_get() {
    let (store, reference, _) = retained_artifact();
    for (field, value) in [
        ("name", json!("objects/wrong")),
        ("raw_sha256", json!("AB".repeat(32))),
        ("byte_length", json!(0)),
        ("byte_length", json!(1_048_577)),
        ("media_type", json!("text/plain")),
        ("retention_revision", json!("")),
    ] {
        let mut value_ref = serde_json::to_value(&reference).unwrap();
        value_ref[field] = value;
        let reference = serde_json::from_value(value_ref).unwrap();
        assert_error(
            read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
            StatusCode::CONFLICT,
            "drv_request_invalid",
            "candidate",
        );
    }
    assert_error(
        read_artifact(
            &store,
            "ev/",
            "candidate",
            &reference,
            reference.byte_length - 1,
        ),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "candidate",
    );
    let state = store.0.lock().unwrap();
    assert!(state.gets.is_empty());
    assert_eq!(state.puts, 0);
}

#[test]
fn artifact_reader_etag_mismatch_is_refused() {
    let (store, mut reference, _) = retained_artifact();
    reference.retention_revision = "other-etag".into();
    assert_error(
        read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "candidate",
    );
    assert_eq!(store.0.lock().unwrap().puts, 0);
}

#[test]
fn artifact_reader_length_mismatch_is_refused() {
    let (store, mut reference, _) = retained_artifact();
    reference.byte_length += 1;
    assert_error(
        read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "candidate",
    );
    assert_eq!(store.0.lock().unwrap().puts, 0);
}

#[test]
fn artifact_reader_sha256_mismatch_is_refused() {
    let (store, reference, mut bytes) = retained_artifact();
    bytes[2] = b'X';
    store.0.lock().unwrap().readback = Some(bytes);
    assert_error(
        read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "candidate",
    );
    assert_eq!(store.0.lock().unwrap().puts, 0);
}

#[test]
fn artifact_reader_store_errors_are_mapped_without_writes_or_retries() {
    for (error, status, code) in store_outcomes() {
        let (store, reference, _) = retained_artifact();
        store.0.lock().unwrap().get_error = Some(error);
        assert_error(
            read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
            status,
            if code == "drv_request_missing" {
                "drv_request_invalid"
            } else {
                code
            },
            "candidate",
        );
        let state = store.0.lock().unwrap();
        assert_eq!(state.gets.len(), 1);
        assert_eq!(state.puts, 0);
    }
}

#[test]
fn dishonest_store_cannot_bypass_envelope_or_artifact_bounds() {
    let (store, reference, bytes) = retained_artifact();
    {
        let mut state = store.0.lock().unwrap();
        state.ignore_bound = true;
        state.readback = Some([bytes.as_slice(), b" "].concat());
    }
    assert_error(
        read_artifact(&store, "ev/", "candidate", &reference, 1_048_576),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "candidate",
    );
    let store = Memory::evidence(vec![b' '; 16_385]);
    store.0.lock().unwrap().ignore_bound = true;
    assert_error(
        read::<Values>(&store, "evidence/", &expected(&binding())),
        StatusCode::CONFLICT,
        "drv_request_invalid",
        "",
    );
    assert_eq!(store.0.lock().unwrap().puts, 0);
}
