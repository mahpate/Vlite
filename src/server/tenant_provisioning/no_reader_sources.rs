//! DD-009 E7, packet B (WP-B4): the trusted live sources of decision
//! 32(b)'s seeded-ABSENT evidence.
//!
//! [`NoReaderSources`] is `no_readers::Sources` for one suffix-owned
//! transfer. Packet B fills in:
//! - **Custody**, read live before and after every inventory call: the
//!   journal and high-water owner, the slot, the target, L and
//!   cancellation. A cached `SuffixOwned` is not enough.
//! - **Operation objects**: every raw one is authenticated through its
//!   retained type and name and `Operations::load`, unknown ancillary
//!   records refuse, and a same-tenant Create is detected.
//! - **Route history**, delegated to packet R
//!   (`Objects::no_reader_route_history`).
//!
//! `Operations::no_reader_domain` resolves the trusted scan scopes from
//! the operations store and the transfer's authority target, never from a
//! request. WP-B3's `reload` and `persist` run over them. Their output is
//! inventory evidence, never C1 or C4 (ruling 6: B never treats B3's
//! inventory as C4, and refuses any other RG, tenant or identity). WP-B1's
//! approval and verifier are consumed, never redesigned.
//!
//! **C4** (decision 36). The intended input is two harness packets retained
//! create-only in the protected evidence container:
//! - `vlite.s8-c4-foundation/1` at the checkpoint;
//! - `vlite.s8-c4-live/1` before each producer call, bound to that call's
//!   [`C4Stage`].
//!
//! Their predicate is `no-legitimate-unretained-reader/1`. There is no
//! signature envelope: authenticity in v1 is that protected retention.
//!
//! The product makes no ARM call. The complete verifier must, on every call:
//! - verifies both packets: canonical bytes, raw and tagged digests, the
//!   live binding against the foundation's, the stage against what B
//!   derives from trusted context, freshness, and single use (journaled);
//! - re-checks itself the custody, the route history, WP-B1 and the B3
//!   reload.
//!
//! The reduced-v1 classifier is the collector's, not a second ARM evaluator.
//! Retained packets are checked against the invocation's connected stores.
//! Evidence uses a bounded GET plus exact returned-ETag equality (amendment 2),
//! together with the artifact's raw hash and length, in production and tests.
#![allow(dead_code)]

use super::trusted_invocation::{AbsentRoster, NoReadersCampaign, StorePair, TrustedInvocation};
use super::*;
use super::{
    no_readers_seam::{NoReadersAuthorizer, VerifiedNoReaders},
    seed::no_readers_authorization as b1,
};
use crate::server::{
    cloud_backup::Target,
    reader_apply::{
        closure::{self, ClosureError},
        enrollment::VerifiedEnrollment,
    },
};
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, CampaignBinding, TaggedDigest,
    },
    reader_apply::no_readers,
};
use no_readers::Sources;
use std::collections::BTreeSet;

/// The C4 foundation packet's schema (decision 35(e)).
pub(in crate::server) const C4_FOUNDATION_SCHEMA: &str = "vlite.s8-c4-foundation/1";
/// The C4 live packet's schema (decision 35(e)).
pub(in crate::server) const C4_LIVE_SCHEMA: &str = "vlite.s8-c4-live/1";
/// The C4 predicate (decision 35(a) and (c)).
pub(in crate::server) const C4_PREDICATE: &str = "no-legitimate-unretained-reader/1";

/// The stage one live packet binds (report section 4.2, `LiveStage`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(in crate::server) enum C4Stage {
    /// D9's publication, before any reservation: the seed's intent and
    /// receipt.
    SeedPreflight {
        seed_intent: ArtifactRef,
        seed_receipt: ArtifactRef,
    },
    /// A suffix producer call.
    SuffixLive(Box<SuffixLiveStage>),
}

/// Decision 36(e): custody and route history are read by B, never supplied here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixLiveStage {
    pub operation_id: String,
    pub attempt_id: String,
    #[serde(deserialize_with = "positive_safe_uint")]
    pub fence: u64,
    pub reservation: ArtifactRef,
}

const SAFE_UINT_MAX: u64 = 9_007_199_254_740_991;

fn safe_uint<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<u64, D::Error> {
    let value = u64::deserialize(decoder)?;
    if value > SAFE_UINT_MAX {
        return Err(serde::de::Error::custom(
            "C4 requires a safe unsigned integer",
        ));
    }
    Ok(value)
}

fn positive_safe_uint<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<u64, D::Error> {
    let value = safe_uint(decoder)?;
    if value == 0 {
        return Err(serde::de::Error::custom("C4 fence must be positive"));
    }
    Ok(value)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::server) enum C4ScanStatus {
    Complete,
    Incomplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(in crate::server) enum C4Continuation {
    Terminal,
    Next { request_sha256: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct C4Page {
    #[serde(deserialize_with = "safe_uint")]
    pub ordinal: u64,
    pub request: ArtifactRef,
    pub response: ArtifactRef,
    #[serde(deserialize_with = "safe_uint")]
    pub status_code: u64,
    pub continuation: C4Continuation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct C4Scan {
    pub kind: String,
    pub request_sha256: String,
    pub pages: Vec<C4Page>,
    pub status: C4ScanStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct C4Bypass {
    pub digest: TaggedDigest,
    pub nonempty: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct C4Request {
    method: String,
    path: String,
}

fn evidence_error(error: StoreError) -> no_readers::Outcome {
    match error {
        StoreError::NotFound | StoreError::Conflict => {
            changed("retained evidence is missing or changed")
        }
        StoreError::Unknown(_) | StoreError::Failed(_) => {
            unreadable("retained evidence is unreadable")
        }
        StoreError::TooLarge => no_readers::Outcome::Refused {
            code: no_readers::Code::Capacity,
            reason: "retained evidence exceeds its byte budget".into(),
        },
    }
}

fn read_artifact(
    store: &dyn ObjectStore,
    reference: &ArtifactRef,
    max: u64,
) -> no_readers::Result<Vec<u8>> {
    if !is_hex(&reference.raw_sha256, 64)
        || reference.name != format!("objects/{}", reference.raw_sha256)
        || reference.byte_length > SAFE_UINT_MAX
        || reference.byte_length > max
        || !(1..=128).contains(&reference.retention_revision.len())
        || !reference
            .retention_revision
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b))
        || !matches!(
            reference.media_type.as_str(),
            "application/json" | "application/x-ndjson" | "text/plain"
        )
    {
        return Err(changed("invalid or unbounded C4 artifact reference"));
    }
    let blob = store
        .get(&reference.name, max)
        .map_err(|error| match error {
            // Its reference's length is within max, so an object over max no
            // longer matches its reference, as with a digest mismatch.
            StoreError::TooLarge => changed("C4 evidence exceeds its reference's byte length"),
            other => evidence_error(other),
        })?;
    if blob.etag != reference.retention_revision {
        return Err(changed("C4 evidence retention revision changed"));
    }
    if blob.bytes.len() as u64 != reference.byte_length
        || sha256_hex(&blob.bytes) != reference.raw_sha256
    {
        return Err(changed("C4 artifact raw SHA-256 or length differs"));
    }
    Ok(blob.bytes)
}

fn canonical<T: Serialize>(value: &T) -> no_readers::Result<Vec<u8>> {
    fn check(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Null => false,
            serde_json::Value::Bool(_) => true,
            serde_json::Value::Number(n) => n.as_u64().is_some_and(|n| n <= SAFE_UINT_MAX),
            serde_json::Value::String(s) => s.bytes().all(|b| (0x20..=0x7e).contains(&b)),
            serde_json::Value::Array(a) => a.iter().all(check),
            serde_json::Value::Object(o) => o
                .iter()
                .all(|(k, v)| k.bytes().all(|b| (0x20..=0x7e).contains(&b)) && check(v)),
        }
    }
    let value = serde_json::to_value(value).map_err(|_| unreadable("invalid C4 JSON shape"))?;
    if !check(&value) {
        return Err(unreadable(
            "C4 semantic JSON is outside its ASCII/safe-integer profile",
        ));
    }
    // serde_json's default BTreeMap sorts the ASCII object keys required by
    // this restricted JCS profile. Legacy B1/B3 encodings never use this helper.
    serde_json::to_vec(&value).map_err(|_| unreadable("C4 canonical encoding failed"))
}

fn decode_canonical<T: serde::de::DeserializeOwned + Serialize>(
    bytes: &[u8],
) -> no_readers::Result<T> {
    let value: T = serde_json::from_slice(bytes)
        .map_err(|_| unreadable("C4 has an unknown, duplicate or invalid field"))?;
    if canonical(&value)? != bytes {
        return Err(unreadable("C4 bytes are not canonical"));
    }
    Ok(value)
}

fn tagged<T: Serialize>(domain: &str, value: &T) -> no_readers::Result<TaggedDigest> {
    let bytes = canonical(value)?;
    let mut hash = Sha256::new();
    for frame in [domain.as_bytes(), bytes.as_slice()] {
        hash.update((frame.len() as u64).to_be_bytes());
        hash.update(frame);
    }
    Ok(TaggedDigest {
        algorithm: "sha256".into(),
        domain: domain.into(),
        value: format!("{:x}", hash.finalize()),
    })
}

fn verify_scan(store: &dyn ObjectStore, scan: &C4Scan) -> no_readers::Result<()> {
    if scan.status != C4ScanStatus::Complete
        || scan.pages.is_empty()
        || scan.pages.len() > 50
        || !is_hex(&scan.request_sha256, 64)
    {
        return Err(unreadable(
            "C4 scan is incomplete or exceeds the page budget",
        ));
    }
    let mut next = &scan.request_sha256;
    let exact = scan.kind == "account"
        || ["container:", "identity:", "role-definition:"]
            .iter()
            .any(|family| scan.kind.starts_with(family));
    if exact && scan.pages.len() != 1 {
        return Err(unreadable("C4 exact GET must be a single page"));
    }
    let mut paths = BTreeSet::new();
    let mut first_path = None;
    for (ordinal, page) in scan.pages.iter().enumerate() {
        if page.ordinal != ordinal as u64
            || page.status_code != 200
            || &page.request.raw_sha256 != next
            || page.request.media_type != "application/json"
            || page.response.media_type != "application/json"
        {
            return Err(unreadable(
                "C4 page order, request chain or status is incomplete",
            ));
        }
        let bytes = read_artifact(store, &page.request, 65_536)?;
        let request: C4Request = decode_canonical(&bytes)?;
        if request.method != "GET"
            || !request.path.starts_with('/')
            || request.path.starts_with("//")
            || request.path.contains('\\')
            || request.path.contains('#')
        {
            return Err(unreadable("C4 request is not an exact relative GET"));
        }
        let url = reqwest::Url::parse(&format!("https://management.azure.com{}", request.path))
            .map_err(|_| unreadable("invalid C4 request path"))?;
        if !paths.insert(request.path.clone()) {
            return Err(unreadable("C4 continuation repeats a request"));
        }
        let stable = (
            request
                .path
                .split('?')
                .next()
                .unwrap_or(&request.path)
                .to_owned(),
            url.query_pairs()
                .filter(|(key, _)| key != "$skiptoken")
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect::<Vec<_>>(),
        );
        if let Some(first) = &first_path {
            if first != &stable
                || url.query_pairs().any(|(key, _)| {
                    !matches!(key.as_ref(), "api-version" | "$filter" | "$skiptoken")
                })
            {
                return Err(unreadable("C4 continuation changes the list or query"));
            }
        } else {
            first_path = Some(stable);
        }
        let response = read_artifact(store, &page.response, 16 * 1024 * 1024)?;
        let body: serde_json::Value = serde_json::from_slice(&response)
            .map_err(|_| unreadable("C4 response is not strict UTF-8 JSON"))?;
        if !body.is_object() {
            return Err(unreadable("C4 response must be an object"));
        }
        let response_next = body.get("nextLink").filter(|value| !value.is_null());
        match &page.continuation {
            C4Continuation::Terminal
                if ordinal + 1 == scan.pages.len() && (exact || response_next.is_none()) => {}
            C4Continuation::Next { request_sha256 }
                if !exact && ordinal + 1 < scan.pages.len() && is_hex(request_sha256, 64) =>
            {
                let link = response_next
                    .and_then(serde_json::Value::as_str)
                    .and_then(|link| link.strip_prefix("https://management.azure.com"))
                    .filter(|path| path.starts_with('/') && !path.starts_with("//"))
                    .ok_or_else(|| unreadable("C4 response lacks its management nextLink"))?;
                let request = C4Request {
                    method: "GET".into(),
                    path: link.into(),
                };
                if sha256_hex(&canonical(&request)?) != *request_sha256 {
                    return Err(unreadable("C4 nextLink hash differs from the next request"));
                }
                next = request_sha256
            }
            _ => return Err(unreadable("C4 page chain lacks its exact terminal")),
        }
    }
    Ok(())
}

fn verify_ledger_prefix(
    foundation: &[u8],
    foundation_records: u64,
    live: &[u8],
    live_records: u64,
) -> no_readers::Result<()> {
    fn records(bytes: &[u8], expected: u64) -> no_readers::Result<Vec<&[u8]>> {
        if expected > SAFE_UINT_MAX || (!bytes.is_empty() && !bytes.ends_with(b"\n")) {
            return Err(unreadable("C4 ledger is truncated or its count is unsafe"));
        }
        let lines: Vec<_> = bytes.split_inclusive(|b| *b == b'\n').collect();
        if lines.len() as u64 != expected
            || lines.iter().any(|line| {
                let body = &line[..line.len() - 1];
                !matches!(
                    serde_json::from_slice::<serde_json::Value>(body),
                    Ok(serde_json::Value::Object(_))
                )
            })
        {
            return Err(unreadable("C4 ledger record count or JSONL differs"));
        }
        Ok(lines)
    }
    let first = records(foundation, foundation_records)?;
    let current = records(live, live_records)?;
    if current.get(..first.len()) != Some(first.as_slice()) {
        return Err(unreadable(
            "C4 live ledger does not extend the foundation byte-for-byte",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Finding {
    code: String,
    disposition: String,
    subject: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Foundation {
    schema: String,
    predicate: String,
    binding: CampaignBinding,
    binding_digest: TaggedDigest,
    seed_authorization: ArtifactRef,
    producer_policy_approval: ArtifactRef,
    evidence_container_id: String,
    ledger: ArtifactRef,
    #[serde(deserialize_with = "safe_uint")]
    ledger_records: u64,
    scans: Vec<C4Scan>,
    bypass: C4Bypass,
    observed_from: String,
    observed_to: String,
    result: String,
    findings: Vec<Finding>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Live {
    schema: String,
    predicate: String,
    foundation: ArtifactRef,
    foundation_digest: TaggedDigest,
    binding_digest: TaggedDigest,
    invocation_id: String,
    stage: C4Stage,
    ledger: ArtifactRef,
    #[serde(deserialize_with = "safe_uint")]
    ledger_records: u64,
    scans: Vec<C4Scan>,
    bypass: C4Bypass,
    observed_from: String,
    observed_to: String,
    result: String,
    findings: Vec<Finding>,
}

struct Evidence<'a> {
    pair: &'a StorePair,
}

impl Evidence<'_> {
    fn read(&self, reference: &ArtifactRef, max: u64) -> no_readers::Result<Vec<u8>> {
        read_artifact(self, reference, max)
    }
}

impl ObjectStore for Evidence<'_> {
    fn get(&self, name: &str, max: u64) -> Result<crate::server::cloud_backup::Blob, StoreError> {
        self.pair
            .store()
            .get(&format!("{}{name}", self.pair.scope().prefix), max)
    }
    fn download(&self, _: &str, _: &mut dyn std::io::Write, _: u64) -> Result<u64, StoreError> {
        Err(StoreError::Failed("C4 evidence is read-only".into()))
    }
    fn put(&self, _: &str, _: &[u8], _: Cond<'_>) -> Result<String, StoreError> {
        Err(StoreError::Failed("C4 evidence is read-only".into()))
    }
    fn put_file(&self, _: &str, _: &std::path::Path, _: Cond<'_>) -> Result<String, StoreError> {
        Err(StoreError::Failed("C4 evidence is read-only".into()))
    }
    fn delete(&self, _: &str) -> Result<(), StoreError> {
        Err(StoreError::Failed("C4 evidence is read-only".into()))
    }
    fn list(&self, _: &str) -> Result<Vec<String>, StoreError> {
        Err(StoreError::Failed(
            "C4 evidence cannot be enumerated".into(),
        ))
    }
}

fn compare_product(
    product: &dyn ObjectStore,
    name: &str,
    evidence: &Evidence<'_>,
    reference: &ArtifactRef,
) -> no_readers::Result<()> {
    if reference.media_type != "application/json" {
        return Err(unreadable("C4 stage product must be JSON"));
    }
    let original = product.get(name, MAX_BYTES).map_err(evidence_error)?;
    let retained = evidence.read(reference, MAX_BYTES)?;
    if original.bytes != retained
        || sha256_hex(&original.bytes) != reference.raw_sha256
        || original.bytes.len() as u64 != reference.byte_length
    {
        return Err(invalid_history("C4 stage differs from exact product bytes"));
    }
    Ok(())
}

fn time_seconds(value: &str) -> no_readers::Result<u64> {
    let invalid = || unreadable("C4 Time must be a real UTC second");
    let b = value.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
        || b.iter()
            .enumerate()
            .any(|(i, b)| ![4, 7, 10, 13, 16, 19].contains(&i) && !b.is_ascii_digit())
    {
        return Err(invalid());
    }
    let number = |start, end| value[start..end].parse::<u64>().map_err(|_| invalid());
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day == 0
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(invalid());
    }
    let months = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day > months[month as usize - 1] {
        return Err(invalid());
    }
    let days = (1970..year)
        .map(|y| if leap(y) { 366 } else { 365 })
        .sum::<u64>()
        + months[..month as usize - 1].iter().sum::<u64>()
        + day
        - 1;
    Ok(days * 86400 + hour * 3600 + minute * 60 + second)
}

fn verify_findings(result: &str, findings: &[Finding]) -> no_readers::Result<()> {
    let mut previous: Option<(&str, &str)> = None;
    let mut refused = false;
    for finding in findings {
        let disposition = match finding.code.as_str() {
            "c4_ledger_unsettled" | "c4_role_unknown" | "c4_scan_incomplete" => "pending",
            "c4_binding_mismatch"
            | "c4_evidence_writer"
            | "c4_grant_mismatch"
            | "c4_gw_archive_grant"
            | "c4_identity_attachment"
            | "c4_image_drift"
            | "c4_protocol_identity_extra_grant"
            | "c4_protocol_identity_federated"
            | "c4_reader_configuration"
            | "c4_storage_posture"
            | "c4_template_drift"
            | "c4_unadmitted_workload"
            | "c4_unledgered_assignment"
            | "c4_unledgered_eligibility"
            | "c4_w1_present" => "refuse",
            _ => return Err(unreadable("unknown C4 finding code")),
        };
        let key = (finding.code.as_str(), finding.subject.as_str());
        if finding.disposition != disposition
            || finding.subject.is_empty()
            || previous.is_some_and(|previous| previous >= key)
        {
            return Err(unreadable("C4 findings are not closed, sorted and unique"));
        }
        refused |= disposition == "refuse";
        previous = Some(key);
    }
    let expected = if refused {
        "REFUSED"
    } else if findings.is_empty() {
        "CANDIDATE"
    } else {
        "INCOMPLETE"
    };
    if result != expected {
        return Err(unreadable("C4 result disagrees with findings"));
    }
    if refused {
        return Err(no_readers::Outcome::Refused {
            code: no_readers::Code::Binding,
            reason: format!(
                "c4_reader_capable_credential: {}",
                findings
                    .iter()
                    .map(|finding| finding.code.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        });
    }
    if result != "CANDIDATE" {
        return Err(unreadable("C4 collection is INCOMPLETE"));
    }
    Ok(())
}

fn container_id(binding: &CampaignBinding, account: &str, container: &str) -> String {
    format!("{}/providers/Microsoft.Storage/storageAccounts/{account}/blobServices/default/containers/{container}",
        binding.resource_group_id).to_ascii_lowercase()
}

fn guid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

fn resource_name(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
}

fn verify_binding(binding: &CampaignBinding) -> no_readers::Result<()> {
    let container = |value: &str| {
        (3..=63).contains(&value.len())
            && value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && value
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
            && value
                .as_bytes()
                .last()
                .is_some_and(u8::is_ascii_alphanumeric)
            && !value.contains("--")
    };
    let scope = |scope: &crate::server::failover::operations::phase_two::lifecycle::suffix::qualification::TrustedStoreScope| {
        (3..=24).contains(&scope.account.len())
            && scope.account.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && scope.endpoint == format!("https://{}.blob.core.windows.net", scope.account)
            && container(&scope.container)
            && scope.prefix.ends_with('/')
    };
    let group = format!("/subscriptions/{}/resourcegroups/", binding.subscription_id);
    if !guid(&binding.subscription_id)
        || !guid(&binding.directory_id)
        || !binding
            .resource_group_id
            .strip_prefix(&group)
            .is_some_and(|name| resource_name(name) && name == name.to_ascii_lowercase())
        || !is_hex(&binding.run_id, 12)
        || !is_hex(&binding.candidate_commit, 40)
        || !is_hex(&binding.harness_commit, 40)
        || !is_hex(&binding.tool_sha256, 64)
        || !is_hex(&binding.binary_sha256, 64)
        || !is_hex(&binding.archive_target_digest.value, 64)
        || !binding
            .image_digest
            .strip_prefix("sha256:")
            .is_some_and(|hash| is_hex(hash, 64))
        || !is_hex(&binding.scope.tenant_id, 32)
        || !is_hex(&binding.scope.lineage, 16)
        || binding.scope.installation_id.is_empty()
        || binding.scope.scope_id.is_empty()
        || ![
            &binding.scope.authority,
            &binding.scope.operations,
            &binding.archive,
        ]
        .into_iter()
        .all(scope)
        || binding.platform.os != "linux"
        || binding.platform.architecture != "x86_64"
        || !(1..=64).contains(&binding.platform.filesystem.len())
        || !binding
            .platform
            .filesystem
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        || !binding.platform.filesystem.as_bytes()[0].is_ascii_lowercase()
            && !binding.platform.filesystem.as_bytes()[0].is_ascii_digit()
    {
        return Err(invalid_history("C4 binding violates its closed v1 profile"));
    }
    let principal = |principal: &crate::server::failover::operations::phase_two::lifecycle::suffix::qualification::Principal| {
        principal.directory_id == binding.directory_id && guid(&principal.object_id)
    };
    if !principal(&binding.principals.run) {
        return Err(invalid_history(
            "C4 run principal differs from its directory",
        ));
    }
    let root = format!(
        "{}/providers/microsoft.managedidentity/userassignedidentities/",
        binding.resource_group_id
    );
    for workload in [
        &binding.principals.w0,
        &binding.principals.gw,
        &binding.principals.drv,
    ] {
        if !principal(&workload.principal)
            || !guid(&workload.client_id)
            || !workload
                .resource_id
                .strip_prefix(&root)
                .is_some_and(|name| resource_name(name) && name == name.to_ascii_lowercase())
            || workload.incarnation.media_type != "application/json"
        {
            return Err(invalid_history(
                "C4 workload incarnation is outside the bound RG or directory",
            ));
        }
    }
    Ok(())
}

fn dynamic_kind(binding: &CampaignBinding, kind: &str) -> bool {
    let Some((family, key)) = kind.split_once(':') else {
        return false;
    };
    if key != key.to_ascii_lowercase() {
        return false;
    }
    if family == "role-definition" {
        let global = "/providers/microsoft.authorization/roledefinitions/";
        let subscription = format!(
            "/subscriptions/{}/providers/microsoft.authorization/roledefinitions/",
            binding.subscription_id
        );
        return key
            .strip_prefix(global)
            .or_else(|| key.strip_prefix(&subscription))
            .is_some_and(guid);
    }
    let root = format!(
        "{}/providers/",
        binding.resource_group_id.to_ascii_lowercase()
    );
    let Some(tail) = key.strip_prefix(&root) else {
        return false;
    };
    let parts: Vec<_> = tail.split('/').collect();
    match (family, parts.as_slice()) {
        (
            "container" | "container-assignments",
            [
                "microsoft.storage",
                "storageaccounts",
                account,
                "blobservices",
                "default",
                "containers",
                container,
            ],
        ) => resource_name(account) && resource_name(container),
        (
            "identity" | "federation",
            ["microsoft.managedidentity", "userassignedidentities", name],
        )
        | ("revisions", ["microsoft.app", "containerapps", name])
        | ("executions", ["microsoft.app", "jobs", name]) => resource_name(name),
        _ => false,
    }
}

fn verify_scans(
    store: &Evidence<'_>,
    binding: &CampaignBinding,
    scans: &[C4Scan],
) -> no_readers::Result<()> {
    let mut required: BTreeSet<String> = [
        "resources",
        "account",
        "containers",
        "rg-assignments",
        "eligibility",
        "local-users",
        "apps",
        "jobs",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let archive = container_id(
        binding,
        &binding.archive.account,
        &binding.archive.container,
    );
    for family in ["container", "container-assignments"] {
        required.insert(format!("{family}:{archive}"));
    }
    for principal in [
        &binding.principals.w0,
        &binding.principals.gw,
        &binding.principals.drv,
    ] {
        for family in ["identity", "federation"] {
            required.insert(format!(
                "{family}:{}",
                principal.resource_id.to_ascii_lowercase()
            ));
        }
        required.insert(format!(
            "principal-assignments:{}",
            principal.principal.object_id.to_ascii_lowercase()
        ));
    }
    required.insert(format!(
        "principal-assignments:{}",
        binding.principals.run.object_id.to_ascii_lowercase()
    ));
    let mut previous: Option<&str> = None;
    for scan in scans {
        if previous.is_some_and(|previous| previous >= scan.kind.as_str())
            || scan.kind != scan.kind.to_ascii_lowercase()
        {
            return Err(invalid_history(
                "C4 scan kinds must be lowercase, bytewise sorted and unique",
            ));
        }
        if !required.remove(&scan.kind) && !dynamic_kind(binding, &scan.kind) {
            return Err(invalid_history(
                "unknown, malformed or out-of-RG C4 scan kind",
            ));
        }
        verify_scan(store, scan)?;
        previous = Some(&scan.kind);
    }
    if !required.is_empty() {
        return Err(unreadable("C4 static scan matrix is incomplete"));
    }
    Ok(())
}

fn verify_artifacts<T: Serialize>(store: &Evidence<'_>, value: &T) -> no_readers::Result<()> {
    fn visit(store: &Evidence<'_>, value: &serde_json::Value) -> no_readers::Result<()> {
        match value {
            serde_json::Value::Object(object) if object.contains_key("raw_sha256") => {
                let reference: ArtifactRef = serde_json::from_value(value.clone())
                    .map_err(|_| unreadable("invalid nested C4 artifact"))?;
                store.read(&reference, 16 * 1024 * 1024)?;
            }
            serde_json::Value::Object(object) => {
                for value in object.values() {
                    visit(store, value)?;
                }
            }
            serde_json::Value::Array(array) => {
                for value in array {
                    visit(store, value)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    visit(
        store,
        &serde_json::to_value(value).map_err(|_| unreadable("invalid C4 packet"))?,
    )
}

fn verify_packets(
    store: &Evidence<'_>,
    binding: &CampaignBinding,
    foundation_ref: &ArtifactRef,
    foundation: &Foundation,
    live: &Live,
    now_ms: u64,
) -> no_readers::Result<()> {
    verify_binding(binding)?;
    if foundation.schema != C4_FOUNDATION_SCHEMA
        || live.schema != C4_LIVE_SCHEMA
        || foundation.predicate != C4_PREDICATE
        || live.predicate != C4_PREDICATE
        || &foundation.binding != binding
        || foundation.binding_digest != tagged("vlite.s8-c4-binding/1", binding)?
        || live.binding_digest != foundation.binding_digest
        || live.foundation != *foundation_ref
        || live.foundation_digest != tagged(C4_FOUNDATION_SCHEMA, foundation)?
        || !is_hex(&live.invocation_id, 32)
    {
        return Err(invalid_history(
            "C4 schema, predicate, binding or tagged digest differs",
        ));
    }
    let evidence = store.pair.scope();
    if evidence.account != binding.archive.account
        || evidence.endpoint != binding.archive.endpoint
        || [
            &binding.archive,
            &binding.scope.authority,
            &binding.scope.operations,
        ]
        .into_iter()
        .any(|scope| scope.endpoint == evidence.endpoint && scope.container == evidence.container)
        || foundation.evidence_container_id
            != container_id(binding, &evidence.account, &evidence.container)
    {
        return Err(invalid_history(
            "C4 evidence container is not the trusted separate container in the archive account",
        ));
    }
    if foundation_ref.media_type != "application/json"
        || foundation.ledger.media_type != "application/x-ndjson"
        || live.ledger.media_type != "application/x-ndjson"
    {
        return Err(unreadable("C4 packet or ledger media type differs"));
    }
    let (first_from, first_to, from, to) = (
        time_seconds(&foundation.observed_from)?,
        time_seconds(&foundation.observed_to)?,
        time_seconds(&live.observed_from)?,
        time_seconds(&live.observed_to)?,
    );
    let now = now_ms / 1000;
    if first_from > first_to
        || from > to
        || from < first_to
        || now.saturating_sub(from) > 300
        || to > now.saturating_add(30)
    {
        return Err(unreadable(
            "C4 live observation is stale, future or out of order",
        ));
    }
    for bypass in [&foundation.bypass, &live.bypass] {
        if bypass.digest.algorithm != "sha256"
            || bypass.digest.domain != "vlite.s8-c4-bypass/1"
            || !is_hex(&bypass.digest.value, 64)
            || (!bypass.nonempty
                && bypass.digest != tagged("vlite.s8-c4-bypass/1", &Vec::<String>::new())?)
        {
            return Err(unreadable("invalid C4 bypass digest"));
        }
    }
    verify_artifacts(store, foundation)?;
    verify_artifacts(store, live)?;
    verify_findings(&foundation.result, &foundation.findings)?;
    verify_findings(&live.result, &live.findings)?;
    verify_scans(store, binding, &foundation.scans)?;
    verify_scans(store, binding, &live.scans)?;
    verify_ledger_prefix(
        &store.read(&foundation.ledger, 16 * 1024 * 1024)?,
        foundation.ledger_records,
        &store.read(&live.ledger, 16 * 1024 * 1024)?,
        live.ledger_records,
    )?;
    match &live.stage {
        C4Stage::SeedPreflight { .. } => {}
        C4Stage::SuffixLive(stage)
            if (1..=128).contains(&stage.operation_id.len())
                && resource_name(&stage.operation_id)
                && (1..=128).contains(&stage.attempt_id.len())
                && resource_name(&stage.attempt_id)
                && (1..=SAFE_UINT_MAX).contains(&stage.fence) => {}
        _ => return Err(invalid_history("invalid C4 suffix stage identifiers")),
    }
    Ok(())
}

/// The stage B expects, from trusted context, never from a packet.
pub(in crate::server) enum C4Expected<'a> {
    /// D9's publication: the tenant's WP-B1 seed-origin chain in the
    /// target's coordination store `coordination`.
    SeedPreflight { invocation: &'a TrustedInvocation },
    /// Pre-claim C4 for G's qualification, bound to trusted staged arguments.
    StagedSuffix {
        invocation: &'a TrustedInvocation,
        intent: &'a Intent,
        attempt_id: &'a str,
        fence: u64,
    },
    /// A suffix producer call: B's own live sources for the suffix-owned
    /// transfer.
    SuffixLive { sources: &'a NoReaderSources<'a> },
}

/// B's verified C4 for one producer call (decision 35(e)). Private and
/// invocation-scoped: no serde, no `Clone`, no `Default`, and only
/// `Operations::verify_campaign_c4` makes one outside tests.
#[derive(Debug)]
pub(in crate::server) struct VerifiedCampaignC4 {
    foundation_digest: TaggedDigest,
    binding_digest: TaggedDigest,
    live_digest: TaggedDigest,
    seed_authorization: ArtifactRef,
    stage: C4Stage,
}

impl VerifiedCampaignC4 {
    /// The foundation's digest, which a D9 candidate binds.
    pub(in crate::server) fn foundation_digest(&self) -> &TaggedDigest {
        &self.foundation_digest
    }

    /// The campaign binding's digest, which a D9 candidate binds.
    pub(in crate::server) fn binding_digest(&self) -> &TaggedDigest {
        &self.binding_digest
    }

    /// This call's live packet's digest.
    pub(in crate::server) fn live_digest(&self) -> &TaggedDigest {
        &self.live_digest
    }

    /// The WP-B1 seed authorization the foundation retains, which a D9
    /// candidate's `wp_b1` names.
    pub(in crate::server) fn seed_authorization(&self) -> &ArtifactRef {
        &self.seed_authorization
    }

    /// The stage this call's live packet bound, as B verified it.
    pub(in crate::server) fn stage(&self) -> &C4Stage {
        &self.stage
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(
        foundation_digest: TaggedDigest,
        binding_digest: TaggedDigest,
        live_digest: TaggedDigest,
        seed_authorization: ArtifactRef,
        stage: C4Stage,
    ) -> Self {
        Self {
            foundation_digest,
            binding_digest,
            live_digest,
            seed_authorization,
            stage,
        }
    }
}

fn unsupported(reason: &str) -> no_readers::Outcome {
    no_readers::Outcome::Unsupported {
        reason: reason.into(),
    }
}

fn changed(reason: &str) -> no_readers::Outcome {
    no_readers::Outcome::Pending {
        category: no_readers::Category::Changed,
        reason: reason.into(),
    }
}

fn unreadable(reason: &str) -> no_readers::Outcome {
    no_readers::Outcome::Pending {
        category: no_readers::Category::Unreadable,
        reason: reason.into(),
    }
}

fn invalid_history(reason: &str) -> no_readers::Outcome {
    no_readers::Outcome::Refused {
        code: no_readers::Code::InvalidHistory,
        reason: reason.into(),
    }
}

fn source_error(error: ApiError) -> no_readers::Outcome {
    match error.code {
        "actuator_fence_stale"
        | "actuator_not_owner"
        | "operation_cancelled"
        | "operation_journal_rolled_back"
        | "lifecycle_not_reserved"
        | "lifecycle_target_mismatch"
        | "operation_terminal" => changed(error.code),
        "operation_state_invalid" => invalid_history(error.code),
        _ => unreadable(error.code),
    }
}

fn live_transfer_target(ops: &Operations, intent: &Intent) -> no_readers::Result<TargetBinding> {
    let current = ops.load(&intent.operation_id).map_err(source_error)?;
    if current.intent != *intent {
        return Err(changed("retained Transfer intent changed"));
    }
    let Payload::Transfer {
        target, tenant_id, ..
    } = &current.intent.payload
    else {
        return Err(invalid_history(
            "no-readers custody requires an authentic Transfer",
        ));
    };
    let binding = ops
        .binding(&intent.operation_id)
        .map_err(source_error)?
        .ok_or_else(|| changed("Transfer target binding is missing"))?;
    if tenant_id != &intent.tenant_id
        || binding.target != *target
        || binding.tenant != intent.tenant_id
        || binding.request_digest != intent.request_digest
    {
        return Err(changed("Transfer target or lifecycle generation changed"));
    }
    Ok(target.clone())
}

fn verify_suffix_stage(
    ops: &Operations,
    invocation: &TrustedInvocation,
    intent: &Intent,
    target: &TargetBinding,
    store: &Evidence<'_>,
    stage: &SuffixLiveStage,
) -> no_readers::Result<()> {
    let landed = transfer::landed(ops, intent)
        .map_err(source_error)?
        .ok_or_else(|| unreadable("landed Transfer is missing"))?;
    let binding = invocation.binding();
    if intent.tenant_id != binding.scope.tenant_id
        || target.installation_id != binding.scope.installation_id
        || target.scope_id != binding.scope.scope_id
        || target.lineage != binding.scope.lineage
        || target.authority_store_id
            != format!(
                "{}/{}",
                binding.scope.authority.endpoint, binding.scope.authority.container
            )
        || target.authority_prefix != binding.scope.authority.prefix
    {
        return Err(invalid_history(
            "C4 suffix scope differs from the held Transfer",
        ));
    }
    let reservation = crate::server::failover::operations::phase_two::reservation_context::resolve_suffix_reservation(
        (invocation.operations().store().clone(), format!("{}failover/", invocation.operations().scope().prefix)),
        landed.phase_two_id(), target, landed.receipt()).map_err(source_error)?;
    compare_product(
        invocation.operations().store().as_ref(),
        reservation.reservation_id(),
        store,
        &stage.reservation,
    )
}

/// `no_readers::Sources` for one suffix-owned transfer (packet B).
pub(in crate::server) struct NoReaderSources<'a> {
    ops: &'a Operations,
    objects: &'a Objects,
    intent: &'a Intent,
    owned: &'a SuffixOwned,
    invocation: Option<&'a TrustedInvocation>,
}

impl NoReaderSources<'_> {
    fn verify_stage_grant(
        &self,
        stage: &SuffixLiveStage,
    ) -> no_readers::Result<no_readers::Custody> {
        let before = self.custody()?;
        if stage.operation_id != self.owned.operation_id()
            || stage.attempt_id != self.owned.attempt()
            || stage.fence != self.owned.fence_generation()
            || before
                .owner
                .as_ref()
                .is_none_or(|owner| owner.attempt != stage.attempt_id || owner.fence != stage.fence)
        {
            return Err(invalid_history("C4 suffix stage differs from held grant"));
        }
        Ok(before)
    }

    fn reload_inventory(
        &self,
        invocation: &TrustedInvocation,
    ) -> no_readers::Result<no_readers::PersistedInventory> {
        let limits = no_readers::Limits {
            page_size: 5000,
            pages: 4096,
            objects: 1_000_000,
            bytes: 256 * 1024 * 1024,
            object_bytes: MAX_BYTES,
            manifest_bytes: 16 * 1024 * 1024,
        };
        let before = self.custody()?;
        let domain = self.ops.no_reader_domain(invocation, self.intent)?;
        let evidence = no_readers::reload(&domain, self, &before, limits)?;
        let receipt =
            no_readers::persist(invocation.authority().store().as_ref(), &evidence, limits)?;
        if self.custody()? != before {
            return Err(changed(
                "custody changed while retaining the inventory manifest",
            ));
        }
        Ok(receipt)
    }

    fn live_transfer(&self) -> no_readers::Result<TargetBinding> {
        if self.owned.operation_id() != self.intent.operation_id {
            return Err(changed("retained Transfer intent changed"));
        }
        let target = live_transfer_target(self.ops, self.intent)?;
        if target.lifecycle_generation != self.owned.lifecycle_generation().into() {
            return Err(changed("Transfer target or lifecycle generation changed"));
        }
        self.ops.suffix_holds(self.owned).map_err(source_error)?;
        let (snapshot, _) = self.objects.read().map_err(source_error)?;
        let entry = snapshot
            .lifecycle(&self.intent.tenant_id)
            .ok_or_else(|| changed("Transfer lifecycle slot is missing"))?;
        match &entry.slot {
            Slot::Reserved {
                operation_id,
                request_digest,
                kind: Kind::Transfer,
                cancellation_requested: false,
                ..
            } if operation_id == &self.intent.operation_id
                && request_digest == &self.intent.request_digest
                && entry.generation == self.owned.lifecycle_generation() => {}
            _ => return Err(changed("Transfer slot, L or cancellation changed")),
        }
        Ok(target)
    }
}

impl no_readers::Sources for NoReaderSources<'_> {
    fn custody(&self) -> no_readers::Result<no_readers::Custody> {
        let target = self.live_transfer()?;
        let journal = self
            .ops
            .journal(&self.intent.operation_id)
            .map_err(source_error)?;
        let log = self
            .ops
            .read_suffix_events(&self.intent.operation_id)
            .map_err(source_error)?;
        let identity = log
            .events
            .last()
            .map(|event| event.event.identity().clone())
            .ok_or_else(|| {
                unreadable("the suffix has not retained its trusted invocation identity")
            })?;
        if identity.attempt != self.owned.attempt()
            || identity.fence != self.owned.fence_generation()
            || identity.operation_id != self.intent.operation_id
            || identity.tenant != self.intent.tenant_id
            || identity.lifecycle_generation != self.owned.lifecycle_generation()
            || identity.authority_store_id != target.authority_store_id
            || identity.authority_prefix != target.authority_prefix
            || identity.target_digest
                != sha256_hex(
                    &serde_json::to_vec(&target)
                        .map_err(|_| invalid_history("Transfer target cannot be encoded"))?,
                )
        {
            return Err(changed("suffix invocation identity is not this live owner"));
        }
        let (snapshot, etag) = self.objects.read().map_err(source_error)?;
        let entry = snapshot
            .lifecycle(&self.intent.tenant_id)
            .ok_or_else(|| changed("Transfer lifecycle slot disappeared"))?;
        let bytes = serde_json::to_vec(entry)
            .map_err(|_| invalid_history("Transfer slot cannot be encoded"))?;
        self.live_transfer()?;
        if etag.is_empty()
            || journal.fence != identity.fence
            || journal.attempt.as_deref() != Some(identity.attempt.as_str())
        {
            return Err(changed("journal owner or slot revision changed"));
        }
        Ok(no_readers::Custody {
            owner: Some(no_readers::Owner {
                attempt: identity.attempt.clone(),
                fence: identity.fence,
            }),
            identity,
            transfer: true,
            cancellation_requested: false,
            slot: no_readers::Reference {
                name: format!("control-state/lifecycle/{}", self.intent.tenant_id),
                digest: sha256_hex(&bytes),
                etag,
            },
        })
    }

    fn route_history(&self) -> no_readers::Result<no_readers::RouteHistory> {
        self.live_transfer()?;
        let result = self.objects.no_reader_route_history(
            &self.intent.tenant_id,
            &self.intent.operation_id,
            self.owned.lifecycle_generation(),
        );
        self.live_transfer()?;
        result
    }

    fn operation_object(
        &self,
        name: &str,
        bytes: &[u8],
    ) -> no_readers::Result<no_readers::OperationObject> {
        let root = format!("{}/operations/", self.ops.prefix);
        let (id, leaf) = name
            .strip_prefix(&root)
            .and_then(|tail| tail.split_once('/'))
            .filter(|(id, _)| is_hex(id, 32))
            .ok_or_else(|| invalid_history("foreign or malformed operation object name"))?;
        let loaded = self.ops.load(id).map_err(source_error)?;
        let intent = &loaded.intent;
        if !is_hex(&intent.tenant_id, 32)
            || intent.payload.validate().is_err()
            || intent
                .payload
                .tenant_id()
                .is_some_and(|tenant| tenant != intent.tenant_id)
            || sha256_hex(
                &serde_json::to_vec(&intent.payload)
                    .map_err(|_| invalid_history("invalid retained payload encoding"))?,
            ) != intent.request_digest
        {
            return Err(invalid_history("invalid retained operation intent"));
        }
        let found = self
            .ops
            .store
            .get(name, MAX_BYTES)
            .map_err(evidence_error)?;
        if found.bytes != bytes {
            return Err(changed("listed operation bytes changed"));
        }
        if found.etag.is_empty() {
            return Err(invalid_history("operation object has no observed revision"));
        }
        let parse =
            || invalid_history("operation object does not match its retained type or owner");
        match leaf {
            "intent.json" => {
                let raw: Intent = serde_json::from_slice(bytes).map_err(|_| parse())?;
                if raw != *intent {
                    return Err(parse());
                }
            }
            "journal.json" => {
                let raw: Journal = serde_json::from_slice(bytes).map_err(|_| parse())?;
                if raw != self.ops.journal(id).map_err(source_error)? {
                    return Err(parse());
                }
            }
            "fence.json" => {
                let raw: FenceMark = serde_json::from_slice(bytes).map_err(|_| parse())?;
                let (mark, _) = self.ops.read_mark(id).map_err(source_error)?;
                if raw.schema != SCHEMA || raw.operation_id != id || raw.fence != mark {
                    return Err(parse());
                }
                self.ops.journal(id).map_err(source_error)?;
            }
            "binding.json" => {
                let raw: binding::Binding = serde_json::from_slice(bytes).map_err(|_| parse())?;
                if Some(raw.clone()) != self.ops.binding(id).map_err(source_error)?
                    || raw.tenant != intent.tenant_id
                    || raw.request_digest != intent.request_digest
                {
                    return Err(parse());
                }
            }
            "terminal.json" => {
                let raw: Terminal = serde_json::from_slice(bytes).map_err(|_| parse())?;
                if Some(raw.clone()) != self.ops.terminal(id).map_err(source_error)?
                    || raw.tenant_id != intent.tenant_id
                    || raw.request_digest != intent.request_digest
                {
                    return Err(parse());
                }
            }
            "delivery.json" => {
                let raw: Delivery = serde_json::from_slice(bytes).map_err(|_| parse())?;
                if Some(raw) != self.ops.delivery(id).map_err(source_error)? {
                    return Err(parse());
                }
            }
            leaf if leaf.starts_with("suffix-events/") => {
                let hash = leaf
                    .strip_prefix("suffix-events/")
                    .and_then(|leaf| leaf.strip_suffix(".json"))
                    .ok_or_else(parse)?;
                let log = self.ops.read_suffix_events(id).map_err(source_error)?;
                if !is_hex(hash, 64)
                    || sha256_hex(bytes) != hash
                    || !log
                        .references
                        .iter()
                        .any(|reference| reference.digest == hash)
                {
                    return Err(parse());
                }
            }
            _ => {
                return Err(invalid_history(
                    "unrecognized ancillary operation history cannot be skipped",
                ));
            }
        }
        let intent_name = self.ops.name(id, "intent.json");
        let retained = self
            .ops
            .store
            .get(&intent_name, MAX_BYTES)
            .map_err(evidence_error)?;
        let reread: Intent = serde_json::from_slice(&retained.bytes).map_err(|_| parse())?;
        if reread != *intent || retained.etag.is_empty() {
            return Err(parse());
        }
        Ok(no_readers::OperationObject {
            tenant: intent.tenant_id.clone(),
            create: matches!(intent.payload, Payload::Create { .. }),
            intent: no_readers::Reference {
                name: intent_name,
                digest: sha256_hex(&retained.bytes),
                etag: retained.etag,
            },
        })
    }
}

struct Authorizer {
    ops: Operations,
    campaign: NoReadersCampaign,
}

fn closure_outcome(error: no_readers::Outcome) -> ClosureError {
    match error {
        no_readers::Outcome::Pending {
            category: no_readers::Category::Changed,
            ..
        } => ClosureError::Changed("no-readers live evidence changed"),
        no_readers::Outcome::Pending { .. } | no_readers::Outcome::Unsupported { .. } => {
            ClosureError::Unavailable("no-readers evidence unavailable")
        }
        no_readers::Outcome::Refused { .. } => ClosureError::Invalid("no-readers evidence refused"),
    }
}

fn seed_outcome(error: b1::AuthorizationError) -> ClosureError {
    match error {
        b1::AuthorizationError::Pending(b1::Pending::Changed) => {
            ClosureError::Changed("seed authorization changed")
        }
        b1::AuthorizationError::Pending(_) | b1::AuthorizationError::Unsupported(_) => {
            ClosureError::Unavailable("seed authorization unavailable")
        }
        b1::AuthorizationError::Refused(b1::Code::Configuration) => {
            ClosureError::Invalid("seed authorization refused: Configuration")
        }
        b1::AuthorizationError::Refused(_) => ClosureError::Invalid("seed authorization refused"),
    }
}

impl NoReadersAuthorizer for Authorizer {
    fn authorize(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &closure::Plan,
    ) -> Result<VerifiedNoReaders, ClosureError> {
        let invocation = self.campaign.invocation();
        let held = self.campaign.held();
        let mut sources = self
            .ops
            .no_reader_sources(held.objects(), held.intent(), held.owned())
            .map_err(closure_outcome)?;
        sources.invocation = Some(invocation);
        let before = sources.custody().map_err(closure_outcome)?;
        let target = sources.live_transfer().map_err(closure_outcome)?;
        let archive: Target = serde_json::from_slice(invocation.archive_target_bytes())
            .map_err(|_| ClosureError::Invalid("archive target JSON"))?;
        archive
            .validate()
            .map_err(|_| ClosureError::Invalid("archive target"))?;
        let store_id =
            crate::server::failover::operations::phase_two::lifecycle::store_id(&archive)
                .map_err(|_| ClosureError::Invalid("archive target store identity"))?;
        let (_, prefix) = invocation.sets().coordination();
        if store_id != target.authority_store_id
            || prefix != target.authority_prefix
            || invocation.binding().scope.tenant_id != held.intent().tenant_id
            || invocation.binding().scope.installation_id != target.installation_id
            || invocation.binding().scope.scope_id != target.scope_id
            || invocation.binding().scope.lineage != target.lineage
        {
            return Err(ClosureError::Invalid("campaign differs from held Transfer"));
        }
        let closure::Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
            return Err(ClosureError::Invalid("plan is not seeded ABSENT"));
        };
        let origin = b1::ResolvedSeedOrigin::from_transfer(
            invocation.sets(),
            &held.intent().tenant_id,
            &target.installation_id,
            &target.scope_id,
            &target.lineage,
            invocation.archive_target_bytes(),
        );
        let seed = b1::verify_no_readers_authorization(
            &origin,
            b1::RetainedAuthorization {
                name: &expected.name,
                bytes,
                etag: &expected.etag,
                expected,
            },
            verified,
            plan,
        )
        .map_err(seed_outcome)?;
        let c4 = self
            .ops
            .verify_campaign_c4(
                invocation.evidence().store().as_ref(),
                invocation.binding(),
                invocation.c4().foundation(),
                invocation.c4().live(),
                C4Expected::SuffixLive { sources: &sources },
            )
            .map_err(closure_outcome)?;
        if c4.seed_authorization().raw_sha256 != seed.reference().sha256 {
            return Err(ClosureError::Invalid(
                "C4 binds different seed authorization bytes",
            ));
        }
        sources
            .reload_inventory(invocation)
            .map_err(closure_outcome)?;
        let after = sources.custody().map_err(closure_outcome)?;
        if before != after {
            return Err(ClosureError::Changed(
                "custody changed during authorization",
            ));
        }
        Ok(VerifiedNoReaders::new(seed, c4))
    }
}

impl Operations {
    fn consume_c4_invocation(
        &self,
        binding: &CampaignBinding,
        invocation_id: &str,
        stage: &C4Stage,
        live: &ArtifactRef,
    ) -> no_readers::Result<()> {
        #[derive(Serialize)]
        struct Consumption<'a> {
            schema: &'static str,
            binding_digest: TaggedDigest,
            invocation_id: &'a str,
            stage: &'a C4Stage,
            live: &'a ArtifactRef,
        }
        if !is_hex(invocation_id, 32) {
            return Err(unreadable(
                "invalid C4 invocation identifier or live reference",
            ));
        }
        let binding_digest = tagged("vlite.s8-c4-binding/1", binding)?;
        let name = format!("{}/c4-invocations/{}.json", self.prefix, invocation_id);
        let bytes = canonical(&Consumption {
            schema: "vlite.s8-c4-consumption/1",
            binding_digest,
            invocation_id,
            stage,
            live,
        })?;
        match self.store.put(&name, &bytes, Cond::Create) {
            Ok(_) | Err(StoreError::Conflict) => {}
            Err(error) => return Err(evidence_error(error)),
        }
        let found = self.store.get(&name, MAX_BYTES).map_err(evidence_error)?;
        if found.bytes != bytes || found.etag.is_empty() {
            return Err(invalid_history(
                "C4 invocation journal is bound to another stage or has no exact readback",
            ));
        }
        Ok(())
    }

    pub(in crate::server) fn no_readers_authorizer(
        &self,
        campaign: NoReadersCampaign,
    ) -> Arc<dyn NoReadersAuthorizer> {
        Arc::new(Authorizer {
            ops: self.clone(),
            campaign,
        })
    }

    /// B's sources (frozen by item 0): the trusted live sources of the
    /// transfer `intent`, whose suffix `owned` holds, over these
    /// operations and the control state `objects`.
    pub(in crate::server) fn no_reader_sources<'a>(
        &'a self,
        objects: &'a Objects,
        intent: &'a Intent,
        owned: &'a SuffixOwned,
    ) -> no_readers::Result<NoReaderSources<'a>> {
        let sources = NoReaderSources {
            ops: self,
            objects,
            intent,
            owned,
            invocation: None,
        };
        sources.live_transfer()?;
        Ok(sources)
    }

    /// Only resolver-paired stores enter the inventory domain.
    pub(in crate::server) fn no_reader_domain<'a>(
        &'a self,
        invocation: &'a TrustedInvocation,
        intent: &Intent,
    ) -> no_readers::Result<no_readers::Domain<'a>> {
        let loaded = self.load(&intent.operation_id).map_err(source_error)?;
        if loaded.intent != *intent || !matches!(intent.payload, Payload::Transfer { .. }) {
            return Err(invalid_history(
                "domain requires an authentic retained Transfer",
            ));
        }
        let operations = invocation.operations();
        let Payload::Transfer {
            target, tenant_id, ..
        } = &intent.payload
        else {
            return Err(invalid_history("domain requires a Transfer"));
        };
        let binding = invocation.binding();
        if !Arc::ptr_eq(operations.store(), &self.store)
            || operations.scope().prefix != format!("{}/", self.prefix)
            || *tenant_id != binding.scope.tenant_id
            || target.installation_id != binding.scope.installation_id
            || target.scope_id != binding.scope.scope_id
            || target.lineage != binding.scope.lineage
            || target.authority_store_id
                != format!(
                    "{}/{}",
                    binding.scope.authority.endpoint, binding.scope.authority.container
                )
            || target.authority_prefix != binding.scope.authority.prefix
        {
            return Err(invalid_history("foreign operations pair"));
        }
        let scope = |pair: &StorePair, prefix: String| no_readers::Scope {
            store_id: format!("{}/{}", pair.scope().endpoint, pair.scope().container),
            container: pair.scope().container.clone(),
            prefix,
        };
        Ok(no_readers::Domain {
            coordination: invocation.authority().store().as_ref(),
            operations: operations.store().as_ref(),
            authority: scope(
                invocation.authority(),
                invocation.authority().scope().prefix.clone(),
            ),
            operation_root: scope(operations, self.prefix.clone()),
        })
    }

    /// B's C4 verifier (frozen by item 0; decision 35(e)), on every
    /// producer call. It reads the `foundation` and `live` packets from
    /// the protected `evidence` store and verifies them against `binding`
    /// and the stage B derives from `expected`.
    pub(in crate::server) fn verify_campaign_c4(
        &self,
        evidence: &dyn ObjectStore,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        expected: C4Expected<'_>,
    ) -> no_readers::Result<VerifiedCampaignC4> {
        let invocation = match &expected {
            C4Expected::SeedPreflight { invocation }
            | C4Expected::StagedSuffix { invocation, .. } => *invocation,
            C4Expected::SuffixLive { sources } => sources
                .invocation
                .ok_or_else(|| unreadable("suffix sources lack the trusted invocation"))?,
        };
        if binding != invocation.binding()
            || !std::ptr::eq(evidence, invocation.evidence().store().as_ref())
            || foundation != invocation.c4().foundation()
            || live != invocation.c4().live()
            || !Arc::ptr_eq(invocation.operations().store(), &self.store)
            || invocation.operations().scope().prefix != format!("{}/", self.prefix)
            || foundation.media_type != "application/json"
            || live.media_type != "application/json"
        {
            return Err(invalid_history(
                "C4 inputs differ from the trusted invocation",
            ));
        }
        let store = Evidence {
            pair: invocation.evidence(),
        };
        let first: Foundation = decode_canonical(&store.read(foundation, 16 * 1024 * 1024)?)?;
        let current: Live = decode_canonical(&store.read(live, 16 * 1024 * 1024)?)?;
        verify_packets(
            &store,
            binding,
            foundation,
            &first,
            &current,
            invocation.now_unix_ms().map_err(source_error)?,
        )?;
        match expected {
            C4Expected::StagedSuffix {
                intent,
                attempt_id,
                fence,
                ..
            } => {
                let C4Stage::SuffixLive(stage) = &current.stage else {
                    return Err(invalid_history("C4 expected suffix-live"));
                };
                if stage.operation_id != intent.operation_id
                    || stage.attempt_id != attempt_id
                    || stage.fence != fence
                {
                    return Err(invalid_history(
                        "C4 suffix stage differs from staged arguments",
                    ));
                }
                let target = live_transfer_target(self, intent)?;
                verify_suffix_stage(self, invocation, intent, &target, &store, stage)?;
            }
            C4Expected::SeedPreflight { .. } => {
                let C4Stage::SeedPreflight {
                    seed_intent,
                    seed_receipt,
                } = &current.stage
                else {
                    return Err(invalid_history("C4 expected seed-preflight"));
                };
                for (leaf, reference) in [
                    ("seed-intent.json", seed_intent),
                    ("seed-receipt.json", seed_receipt),
                ] {
                    let name = format!(
                        "{}seed-origins/v1/{}/{leaf}",
                        invocation.authority().scope().prefix,
                        binding.scope.tenant_id
                    );
                    compare_product(
                        invocation.authority().store().as_ref(),
                        &name,
                        &store,
                        reference,
                    )?;
                }
            }
            C4Expected::SuffixLive { sources } => {
                let C4Stage::SuffixLive(stage) = &current.stage else {
                    return Err(invalid_history("C4 expected suffix-live"));
                };
                let before = sources.verify_stage_grant(stage)?;
                let target = sources.live_transfer()?;
                verify_suffix_stage(self, invocation, sources.intent, &target, &store, stage)?;
                if sources.custody()? != before {
                    return Err(changed("custody changed during C4 verification"));
                }
            }
        }
        self.consume_c4_invocation(binding, &current.invocation_id, &current.stage, live)?;
        Ok(VerifiedCampaignC4 {
            foundation_digest: tagged(C4_FOUNDATION_SCHEMA, &first)?,
            binding_digest: first.binding_digest,
            live_digest: tagged(C4_LIVE_SCHEMA, &current)?,
            seed_authorization: first.seed_authorization,
            stage: current.stage,
        })
    }

    pub(in crate::server) fn no_reader_roster(
        &self,
        campaign: &NoReadersCampaign,
    ) -> Result<AbsentRoster, ClosureError> {
        let invocation = campaign.invocation();
        if !Arc::ptr_eq(invocation.operations().store(), &self.store) {
            return Err(ClosureError::Invalid(
                "roster uses foreign operation records",
            ));
        }
        let held = campaign.held();
        let sources = self
            .no_reader_sources(held.objects(), held.intent(), held.owned())
            .map_err(closure_outcome)?;
        let before = sources.custody().map_err(closure_outcome)?;
        let target = sources.live_transfer().map_err(closure_outcome)?;
        let origin = b1::ResolvedSeedOrigin::from_transfer(
            invocation.sets(),
            &held.intent().tenant_id,
            &target.installation_id,
            &target.scope_id,
            &target.lineage,
            invocation.archive_target_bytes(),
        );
        let seed = b1::load_no_readers_authorization(&origin).map_err(seed_outcome)?;
        let revision = tagged(
            "vlite.dd009-absent-roster/1",
            &serde_json::json!({
                "authorization": seed.reference(),
                "configuration_sha256": seed.configuration_sha256(),
            }),
        )
        .map_err(closure_outcome)?
        .value;
        if sources.custody().map_err(closure_outcome)? != before {
            return Err(ClosureError::Changed(
                "custody changed during roster verification",
            ));
        }
        AbsentRoster::new(seed.configuration_sha256().into(), revision)
    }
}

#[cfg(test)]
#[path = "no_reader_sources_tests.rs"]
mod tests;
// DD-009 E7 item 9, BK-G3: lane B's approved-empty campaign, for the B+K
// pair under E5 in the suffix tree, which cannot name the test fixture.
#[cfg(test)]
pub(in crate::server) use tests::bk_composition::SuffixComposition;
