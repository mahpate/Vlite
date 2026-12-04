#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41 W6: P5 wires this into the post-checkpoint verbs.

use crate::server::{
    ApiError,
    cloud_backup::{Cond, ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::TaggedDigest,
};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

pub(in crate::server) const STEPS: [&str; 4] = ["d9", "xfer", "stage", "work"];
const MAX_BYTES: u64 = 65_536;
const MAX_SAFE_UINT: u64 = 9_007_199_254_740_991;

pub(in crate::server) struct Expected<'a> {
    pub run_id: &'a str,
    pub tenant_id: &'a str,
    pub binding_digest: &'a TaggedDigest,
    pub step: &'a str,
    pub n: u64,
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

pub(in crate::server) fn read<V: DeserializeOwned + Serialize>(
    evidence: &dyn ObjectStore,
    evidence_prefix: &str,
    expected: &Expected<'_>,
) -> Result<Request<V>, ApiError> {
    let Expected { step, n, .. } = *expected;
    check_prefix(evidence_prefix, step, n)?;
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
    let envelope: Envelope<V> = serde_json::from_slice(&blob.bytes)
        .map_err(|_| invalid(step, n, "request envelope is malformed"))?;
    let encoded = canonical(&envelope).map_err(|check| invalid(step, n, check))?;
    if encoded != blob.bytes {
        return Err(invalid(step, n, "request bytes are not canonical"));
    }
    if envelope.schema != "vlite.s8-drv-request/1" {
        return Err(invalid(
            step,
            n,
            "request schema is not vlite.s8-drv-request/1",
        ));
    }
    for (field, matches) in [
        ("run_id", envelope.run_id == expected.run_id),
        ("tenant_id", envelope.tenant_id == expected.tenant_id),
        (
            "binding_digest",
            &envelope.binding_digest == expected.binding_digest,
        ),
        ("step", envelope.step == step),
        ("n", envelope.n == n),
    ] {
        if !matches {
            return Err(refusal(
                step,
                n,
                StatusCode::CONFLICT,
                "drv_request_mismatch",
                &format!("{field} differs from trusted input"),
            ));
        }
    }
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
                "marker create was not confirmed; do not retry",
            ));
        }
    }
    let blob = operations.get(&name, 4096).map_err(|error| match error {
        StoreError::Unknown(_) | StoreError::Failed(_) => {
            unavailable(step, n, "marker readback was not confirmed")
        }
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

fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>, &'static str> {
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

fn invalid(step: &str, n: u64, check: &str) -> ApiError {
    refusal(step, n, StatusCode::CONFLICT, "drv_request_invalid", check)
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
