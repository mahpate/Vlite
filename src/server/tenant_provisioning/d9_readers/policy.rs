#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41: P5 wires this into G's LiveBindings.

use serde::{Deserialize, Serialize};

use crate::server::{
    ApiError, cloud_backup::is_sha256,
    failover::operations::phase_two::lifecycle::suffix::qualification::PrerequisiteKind,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::server) enum PolicyStatus {
    Draft,
    Approved,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct AcceptorPolicy {
    pub schema: String,
    pub status: PolicyStatus,
    pub domain: String,
    pub repository: String,
    pub resource_group_id: String,
    pub run_actor: RunActor,
    pub acceptor: Acceptor,
    pub capacity: Capacity,
    pub s7: S7Policy,
    pub capabilities: [CapabilityPolicy; 3],
    pub controls: Controls,
    pub locators: Locators,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct RunActor {
    pub directory_id: String,
    pub object_id_sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Acceptor {
    pub verb: String,
    pub authentication_kind: String,
    pub workload: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Capacity {
    pub approved_records: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct RequiredCase {
    pub target: String,
    pub case: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct S7Policy {
    pub workflow_path: String,
    pub job_name: String,
    pub required_cases: Vec<RequiredCase>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct CapabilityPolicy {
    pub kind: PrerequisiteKind,
    pub protocol: String,
    pub job_name: String,
    pub required_cases: Vec<RequiredCase>,
    pub residuals: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Controls {
    pub campaign_ended: String,
    pub revoked_prefix: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Locators {
    pub request_prefix: String,
    pub image_receipt: String,
}

pub(in crate::server) fn parse_acceptor_policy(bytes: &[u8]) -> Result<AcceptorPolicy, ApiError> {
    if bytes.len() > 65_536 {
        return Err(missing("policy exceeds 65536 bytes"));
    }
    let policy: AcceptorPolicy =
        serde_json::from_slice(bytes).map_err(|_| missing("policy is malformed"))?;
    if canonical(&policy)? != bytes {
        return Err(missing("policy is not canonical"));
    }
    for (actual, expected, check) in [
        (
            policy.schema.as_str(),
            "vlite.s8-acceptor-policy/1",
            "schema",
        ),
        (&policy.domain, "s8-campaign", "domain"),
        (&policy.repository, "mahpate/Vlite", "repository"),
        (
            &policy.acceptor.verb,
            "tenant-deployment d9-accept",
            "acceptor verb",
        ),
        (
            &policy.acceptor.authentication_kind,
            "entra-managed-identity",
            "acceptor authentication kind",
        ),
        (&policy.acceptor.workload, "drv", "acceptor workload"),
        (
            &policy.controls.campaign_ended,
            "control/v1/campaign-ended.json",
            "campaign-ended locator",
        ),
        (
            &policy.controls.revoked_prefix,
            "control/v1/revoked/",
            "revocation locator",
        ),
        (
            &policy.locators.request_prefix,
            "requests/v1/",
            "request locator",
        ),
        (
            &policy.locators.image_receipt,
            "receipts/v1/image.json",
            "image receipt locator",
        ),
    ] {
        if actual != expected {
            return Err(missing(check));
        }
    }
    let rg = policy
        .resource_group_id
        .strip_prefix("/subscriptions/")
        .and_then(|tail| tail.split_once("/resourcegroups/"));
    if !rg.is_some_and(|(subscription, name)| {
        uuid(subscription)
            && !name.is_empty()
            && name.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'.' | b'_' | b'(' | b')' | b'-')
            })
    }) {
        return Err(missing("resource group ID"));
    }
    if !uuid(&policy.run_actor.directory_id) {
        return Err(missing("run actor directory ID"));
    }
    if !is_sha256(&policy.run_actor.object_id_sha256) {
        return Err(missing("run actor object ID hash"));
    }
    let records = &policy.capacity.approved_records;
    if records.is_empty()
        || records.iter().any(|s| !is_sha256(s))
        || records.windows(2).any(|p| p[0] >= p[1])
    {
        return Err(missing("capacity approved records"));
    }
    if !policy.s7.workflow_path.starts_with(".github/workflows/") {
        return Err(missing("S7 workflow path"));
    }
    check_cases(&policy.s7.job_name, &policy.s7.required_cases)?;
    for (capability, kind) in policy.capabilities.iter().zip([
        PrerequisiteKind::S2C,
        PrerequisiteKind::S3B2,
        PrerequisiteKind::CrS41,
    ]) {
        if capability.kind != kind {
            return Err(missing("capability kinds or order"));
        }
        if capability.protocol.is_empty() {
            return Err(missing("capability protocol is empty"));
        }
        check_cases(&capability.job_name, &capability.required_cases)?;
        if capability.residuals.iter().any(String::is_empty) {
            return Err(missing("capability residual is empty"));
        }
    }
    Ok(policy)
}

fn missing(check: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 D9 v1 policy: {check}"),
    )
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

fn check_cases(job_name: &str, cases: &[RequiredCase]) -> Result<(), ApiError> {
    if job_name.is_empty() {
        return Err(missing("job name is empty"));
    }
    if cases.is_empty()
        || cases
            .iter()
            .any(|c| c.target.is_empty() || c.case.is_empty())
        || cases
            .windows(2)
            .any(|p| (&p[0].target, &p[0].case) >= (&p[1].target, &p[1].case))
    {
        return Err(missing(
            "required cases must be nonempty and strictly ascending",
        ));
    }
    Ok(())
}

fn canonical<T: Serialize>(value: &T) -> Result<Vec<u8>, ApiError> {
    // G's restricted profile makes sorted serde_json maps use JCS ordering.
    fn restricted(value: &serde_json::Value) -> bool {
        use serde_json::Value;
        match value {
            Value::String(s) => s.len() <= 4096 && s.bytes().all(|b| (0x20..=0x7e).contains(&b)),
            Value::Number(n) => n.as_u64().is_some_and(|n| n <= 9_007_199_254_740_991),
            Value::Array(values) => values.iter().all(restricted),
            Value::Object(values) => values.iter().all(|(k, v)| k.is_ascii() && restricted(v)),
            _ => false,
        }
    }
    let value = serde_json::to_value(value).map_err(|_| missing("policy encoding failed"))?;
    if !restricted(&value) {
        return Err(missing(
            "policy is outside the restricted canonical profile",
        ));
    }
    serde_json::to_vec(&value).map_err(|_| missing("policy encoding failed"))
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
