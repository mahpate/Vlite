use crate::server::{
    ApiError,
    cloud_backup::{Cond, ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, TaggedDigest,
    },
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

pub(in crate::server) const STEPS: [&str; 5] = ["d9", "xfer", "stage", "work", "suffix"];
const MAX_BYTES: u64 = 16_384;
const MAX_ARTIFACT_BYTES: u64 = 1_048_576;
const MAX_SAFE_UINT: u64 = 9_007_199_254_740_991;

pub(in crate::server) struct Expected<'a> {
    pub run_id: Option<&'a str>,
    pub tenant_id: &'a str,
    pub binding_digest: Option<&'a TaggedDigest>,
    pub step: &'a str,
    pub n: u64,
}

pub(in crate::server) trait StepValues: DeserializeOwned + Serialize {
    const STEPS: &'static [&'static str];
    fn check_fields(_value: &serde_json::Value) -> Result<(), &'static str> {
        Ok(())
    }
    fn check(&self) -> Result<(), &'static str>;
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct D9Values {
    pub c4_packet: ArtifactRef,
    pub candidate: ArtifactRef,
    pub expected_candidate_digest: TaggedDigest,
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct XferValues {
    pub request: ArtifactRef,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct OperationValues {
    pub operation_id: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixValues {
    pub operation_id: String,
    pub suffix_attempt: String,
    pub suffix_fence: u64,
    pub campaign_binding: ArtifactRef,
    pub c4_foundation: ArtifactRef,
    pub c4_live: ArtifactRef,
    pub successor_route: ArtifactRef,
}

impl StepValues for D9Values {
    const STEPS: &'static [&'static str] = &["d9"];

    fn check_fields(value: &serde_json::Value) -> Result<(), &'static str> {
        field::<ArtifactRef>(value, "c4_packet")?;
        field::<ArtifactRef>(value, "candidate")?;
        field::<TaggedDigest>(value, "expected_candidate_digest")?;
        field::<String>(value, "idempotency_key")
    }

    fn check(&self) -> Result<(), &'static str> {
        form(
            artifact_form(&self.c4_packet, MAX_ARTIFACT_BYTES),
            "c4_packet",
        )?;
        form(
            artifact_form(&self.candidate, MAX_ARTIFACT_BYTES),
            "candidate",
        )?;
        form(
            tagged_form(
                &self.expected_candidate_digest,
                "vlite.dd009-d9-candidate/1",
            ),
            "expected_candidate_digest",
        )?;
        form(super::is_hex(&self.idempotency_key, 64), "idempotency_key")
    }
}
impl StepValues for XferValues {
    const STEPS: &'static [&'static str] = &["xfer"];

    fn check_fields(value: &serde_json::Value) -> Result<(), &'static str> {
        field::<ArtifactRef>(value, "request")
    }

    fn check(&self) -> Result<(), &'static str> {
        form(artifact_form(&self.request, MAX_ARTIFACT_BYTES), "request")
    }
}
impl StepValues for OperationValues {
    const STEPS: &'static [&'static str] = &["work", "stage"];

    fn check_fields(value: &serde_json::Value) -> Result<(), &'static str> {
        field::<String>(value, "operation_id")
    }

    fn check(&self) -> Result<(), &'static str> {
        form(super::is_hex(&self.operation_id, 32), "operation_id")
    }
}
impl StepValues for SuffixValues {
    const STEPS: &'static [&'static str] = &["suffix"];

    fn check_fields(value: &serde_json::Value) -> Result<(), &'static str> {
        field::<String>(value, "operation_id")?;
        field::<String>(value, "suffix_attempt")?;
        field::<u64>(value, "suffix_fence")?;
        field::<ArtifactRef>(value, "campaign_binding")?;
        field::<ArtifactRef>(value, "c4_foundation")?;
        field::<ArtifactRef>(value, "c4_live")?;
        field::<ArtifactRef>(value, "successor_route")
    }

    fn check(&self) -> Result<(), &'static str> {
        form(super::is_hex(&self.operation_id, 32), "operation_id")?;
        form(
            super::campaign_binding::stage_id(&self.suffix_attempt),
            "suffix_attempt",
        )?;
        form(
            (1..=MAX_SAFE_UINT).contains(&self.suffix_fence),
            "suffix_fence",
        )?;
        form(
            artifact_form(&self.campaign_binding, MAX_ARTIFACT_BYTES),
            "campaign_binding",
        )?;
        form(
            artifact_form(&self.c4_foundation, MAX_ARTIFACT_BYTES),
            "c4_foundation",
        )?;
        form(artifact_form(&self.c4_live, MAX_ARTIFACT_BYTES), "c4_live")?;
        form(
            artifact_form(&self.successor_route, 16_384),
            "successor_route",
        )
    }
}

fn form(valid: bool, field: &'static str) -> Result<(), &'static str> {
    if valid { Ok(()) } else { Err(field) }
}

fn field<T: DeserializeOwned + Serialize>(
    value: &serde_json::Value,
    name: &'static str,
) -> Result<(), &'static str> {
    let decoded: T = serde_json::from_value(value[name].clone()).map_err(|_| name)?;
    canonical(&decoded).map(|_| ()).map_err(|_| name)
}

fn tagged_form(digest: &TaggedDigest, domain: &str) -> bool {
    digest.algorithm == "sha256" && digest.domain == domain && super::is_hex(&digest.value, 64)
}

fn artifact_form(reference: &ArtifactRef, max: u64) -> bool {
    super::is_hex(&reference.raw_sha256, 64)
        && reference.name == format!("objects/{}", reference.raw_sha256)
        && (1..=max).contains(&reference.byte_length)
        && reference.media_type == "application/json"
        && !reference.retention_revision.is_empty()
}

pub(in crate::server) fn read_artifact(
    store: &dyn ObjectStore,
    prefix: &str,
    field: &str,
    reference: &ArtifactRef,
    max: u64,
) -> Result<Vec<u8>, ApiError> {
    let invalid = |check: &str| {
        ApiError::new(
            StatusCode::CONFLICT,
            "drv_request_invalid",
            format!("DD-009 W6 request artifact: {field}: {check}"),
        )
    };
    if !artifact_form(reference, max) {
        return Err(invalid("artifact reference has invalid form"));
    }
    if !prefix.is_empty() && !prefix.ends_with('/') {
        return Err(invalid("prefix must be empty or end with /"));
    }
    let blob = store
        .get(
            &format!("{prefix}{}", reference.name),
            reference.byte_length,
        )
        .map_err(|error| match error {
            StoreError::NotFound => invalid("the referenced artifact is missing"),
            StoreError::TooLarge | StoreError::Conflict => {
                invalid("artifact fetch was oversized or conflicting")
            }
            StoreError::Unknown(_) | StoreError::Failed(_) => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "drv_request_unavailable",
                format!("DD-009 W6 request artifact: {field}: artifact fetch was not confirmed"),
            ),
        })?;
    if blob.etag != reference.retention_revision {
        return Err(invalid("artifact ETag differs from retention_revision"));
    }
    if blob.bytes.len() as u64 != reference.byte_length {
        return Err(invalid("artifact length differs from byte_length"));
    }
    if format!("{:x}", Sha256::digest(&blob.bytes)) != reference.raw_sha256 {
        return Err(invalid("artifact SHA-256 differs from raw_sha256"));
    }
    Ok(blob.bytes)
}

pub(in crate::server) fn locator(step: &str, n: u64) -> Result<String, ApiError> {
    if !STEPS.contains(&step) || n > 9 {
        return Err(invalid(
            step,
            n,
            "step or n is outside the fixed locator pool",
        ));
    }
    Ok(format!("requests/v1/{step}/{n}.json"))
}

#[derive(Debug)]
pub(in crate::server) struct Request<V> {
    pub run_id: String,
    pub tenant_id: String,
    pub binding_digest: TaggedDigest,
    pub step: String,
    pub n: u64,
    pub values: V,
    pub raw_sha256: String,
    pub etag: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope<V> {
    schema: String,
    run_id: String,
    tenant_id: String,
    binding_digest: TaggedDigest,
    step: String,
    n: u64,
    values: V,
}

pub(in crate::server) fn read<V: StepValues>(
    evidence: &dyn ObjectStore,
    evidence_prefix: &str,
    expected: &Expected<'_>,
) -> Result<Request<V>, ApiError> {
    let Expected { step, n, .. } = *expected;
    check_prefix(evidence_prefix, step, n)?;
    if !V::STEPS.contains(&step) {
        return Err(invalid(step, n, "step does not serve this values type"));
    }
    let name = format!("{evidence_prefix}{}", locator(step, n)?);
    let blob = evidence
        .get(&name, MAX_BYTES)
        .map_err(|error| match error {
            StoreError::NotFound => refusal(
                step,
                n,
                StatusCode::CONFLICT,
                "drv_request_missing",
                "request object is missing",
            ),
            StoreError::TooLarge | StoreError::Conflict => {
                invalid(step, n, "request fetch was oversized or conflicting")
            }
            StoreError::Unknown(_) | StoreError::Failed(_) => {
                unavailable(step, n, "request fetch was not confirmed")
            }
        })?;
    if blob.etag.is_empty() || blob.bytes.len() as u64 > MAX_BYTES {
        return Err(invalid(
            step,
            n,
            "request ETag is empty or bytes exceed the bound",
        ));
    }
    // Inspect field forms separately so even type errors name only the field,
    // never serde's diagnostic (which can echo untrusted input).
    let fields: serde_json::Value = serde_json::from_slice(&blob.bytes)
        .map_err(|_| invalid(step, n, "request envelope is malformed"))?;
    for (field, valid) in [
        (
            "schema",
            fields["schema"].as_str() == Some("vlite.s8-drv-request/1"),
        ),
        (
            "run_id",
            fields["run_id"]
                .as_str()
                .is_some_and(|s| super::is_hex(s, 12)),
        ),
        (
            "tenant_id",
            fields["tenant_id"]
                .as_str()
                .is_some_and(|s| super::is_hex(s, 32)),
        ),
        (
            "binding_digest",
            serde_json::from_value::<TaggedDigest>(fields["binding_digest"].clone())
                .is_ok_and(|digest| tagged_form(&digest, "vlite.s8-c4-binding/1")),
        ),
        (
            "step",
            fields["step"].as_str().is_some_and(|s| STEPS.contains(&s)),
        ),
        ("n", fields["n"].as_u64().is_some_and(|n| n <= 9)),
    ] {
        if !valid {
            return Err(invalid(step, n, &format!("{field} has invalid form")));
        }
    }
    V::check_fields(&fields["values"])
        .map_err(|field| invalid(step, n, &format!("{field} has invalid form")))?;
    let envelope: Envelope<V> = serde_json::from_slice(&blob.bytes)
        .map_err(|_| invalid(step, n, "values or envelope fields are malformed"))?;
    let encoded = canonical(&envelope).map_err(|check| invalid(step, n, check))?;
    if encoded != blob.bytes {
        return Err(invalid(step, n, "request bytes are not canonical"));
    }
    for (field, matches) in [
        (
            "run_id",
            expected.run_id.is_none_or(|run| envelope.run_id == run),
        ),
        ("tenant_id", envelope.tenant_id == expected.tenant_id),
        (
            "binding_digest",
            expected
                .binding_digest
                .is_none_or(|digest| &envelope.binding_digest == digest),
        ),
        ("step", envelope.step == step),
        ("n", envelope.n == n),
    ] {
        if !matches {
            return Err(mismatch(step, n, field));
        }
    }
    envelope
        .values
        .check()
        .map_err(|field| invalid(step, n, &format!("{field} has invalid form")))?;
    Ok(Request {
        run_id: envelope.run_id,
        tenant_id: envelope.tenant_id,
        binding_digest: envelope.binding_digest,
        step: envelope.step,
        n: envelope.n,
        values: envelope.values,
        raw_sha256: format!("{:x}", Sha256::digest(&blob.bytes)),
        etag: blob.etag,
    })
}

#[derive(Debug)]
pub(in crate::server) struct Consumed {
    pub name: String,
    pub etag: String,
}

pub(in crate::server) fn consume<V>(
    operations: &dyn ObjectStore,
    operations_prefix: &str,
    request: &Request<V>,
) -> Result<Consumed, ApiError> {
    let step = request.step.as_str();
    let n = request.n;
    check_prefix(operations_prefix, step, n)?;
    locator(step, n)?;
    let name = format!("{operations_prefix}requests/v1/consumed/{step}/{n}.json");
    #[derive(Serialize)]
    struct Marker<'a> {
        n: u64,
        request_sha256: &'a str,
        schema: &'static str,
        step: &'a str,
    }
    let bytes = canonical(&Marker {
        n,
        request_sha256: &request.raw_sha256,
        schema: "vlite.s8-drv-request-consumed/1",
        step,
    })
    .map_err(|check| invalid(step, n, check))?;
    match operations.put(&name, &bytes, Cond::Create) {
        Ok(_) => {}
        Err(StoreError::Conflict) => {
            return Err(refusal(
                step,
                n,
                StatusCode::CONFLICT,
                "drv_request_consumed",
                "request was already consumed",
            ));
        }
        Err(_) => {
            return Err(unavailable(
                step,
                n,
                "marker create was not confirmed; never reuse this n: a retry takes the step's next n",
            ));
        }
    }
    let blob = operations.get(&name, 4096).map_err(|error| match error {
        StoreError::Unknown(_) | StoreError::Failed(_) => unavailable(
            step,
            n,
            "marker readback was not confirmed; never reuse this n: a retry takes the step's next n",
        ),
        _ => invalid(
            step,
            n,
            "marker readback is missing, oversized or conflicting",
        ),
    })?;
    if blob.bytes != bytes || blob.etag.is_empty() {
        return Err(invalid(
            step,
            n,
            "marker readback differs or its ETag is empty",
        ));
    }
    Ok(Consumed {
        name,
        etag: blob.etag,
    })
}

fn check_prefix(prefix: &str, step: &str, n: u64) -> Result<(), ApiError> {
    if !prefix.is_empty() && !prefix.ends_with('/') {
        return Err(invalid(step, n, "prefix must be empty or end with /"));
    }
    Ok(())
}

pub(super) fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>, &'static str> {
    // G's restricted profile makes sorted JSON maps canonical without JCS.
    fn string(s: &str) -> bool {
        s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b))
    }
    fn restricted(value: &serde_json::Value) -> bool {
        use serde_json::Value;
        match value {
            Value::String(s) => string(s),
            Value::Number(n) => n.as_u64().is_some_and(|n| n <= MAX_SAFE_UINT),
            Value::Array(values) => values.iter().all(restricted),
            Value::Object(values) => values.iter().all(|(k, v)| string(k) && restricted(v)),
            _ => false,
        }
    }
    let value = serde_json::to_value(value).map_err(|_| "record encoding failed")?;
    if !restricted(&value) {
        return Err("record is outside the restricted canonical profile");
    }
    let bytes = serde_json::to_vec(&value).map_err(|_| "record encoding failed")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("record exceeds the bounded size");
    }
    Ok(bytes)
}

/// A request, or a value it references, that is not what its step reads
/// (the addendum's sections B and C): 409 `drv_request_invalid`, naming the
/// check and never a value.
pub(in crate::server) fn invalid(step: &str, n: u64, check: &str) -> ApiError {
    refusal(step, n, StatusCode::CONFLICT, "drv_request_invalid", check)
}

/// A request field, or what it names, that differs from its trusted input
/// (the addendum's section D): 409 `drv_request_mismatch`, naming the field
/// and never a value.
pub(in crate::server) fn mismatch(step: &str, n: u64, field: &str) -> ApiError {
    refusal(
        step,
        n,
        StatusCode::CONFLICT,
        "drv_request_mismatch",
        &format!("{field} differs from trusted input"),
    )
}

fn unavailable(step: &str, n: u64, check: &str) -> ApiError {
    refusal(
        step,
        n,
        StatusCode::SERVICE_UNAVAILABLE,
        "drv_request_unavailable",
        check,
    )
}

fn refusal(step: &str, n: u64, status: StatusCode, code: &'static str, check: &str) -> ApiError {
    ApiError::new(
        status,
        code,
        format!("DD-009 W6 request {step}/{n}: {check}"),
    )
}

#[cfg(test)]
#[path = "drv_request_tests.rs"]
mod tests;
