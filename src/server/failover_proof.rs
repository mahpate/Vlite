#![cfg_attr(not(test), allow(dead_code))]

//! Offline evidence parsing only. No constructor is available outside tests.

use std::collections::{BTreeMap, BTreeSet};

use super::unique_json::UniqueJson;
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use sha2::{Digest, Sha256};

const API_VERSION: &str = "2026-07-01";
const BASE: &str = "https://management.azure.com";
const BODY_MAX: usize = 4 * 1024 * 1024;
const MAX_PAGES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum RevisionMode {
    Single,
    Multiple,
}

/// Trusted retained identity, not a browser-supplied request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct FenceBinding {
    app_resource_id: String,
    environment_resource_id: String,
    app_created_at: String,
    installation_id: String,
    scope_id: String,
    lineage: String,
    authority_store_id: String,
    authority_prefix: String,
    target_id: String,
    route_receipt_digest: String,
    lifecycle_generation: u64,
    revision_mode: RevisionMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProofError {
    Unavailable,
    BindingMismatch,
    Invalid,
    NotStopped,
    Continuation,
    Drift,
    Stale,
}

/// One authenticated read and the wall-clock interval (Unix milliseconds) in
/// which the request was sent and its response fully received.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct FenceRead {
    body: Vec<u8>,
    started_ms: u64,
    finished_ms: u64,
}

/// Implementors must supply authenticated, read-only observations. There is
/// intentionally no production implementation, credentials, or network client.
trait AuthenticatedFenceReads {
    fn authority_binding(&mut self) -> Result<FenceBinding, ProofError>;
    fn read(&mut self, resource: &str) -> Result<FenceRead, ProofError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WriterFenceProof {
    binding: FenceBinding,
    revisions: BTreeMap<String, Value>,
    observations: Vec<(String, FenceRead)>,
    evidence_digest: String,
}

impl WriterFenceProof {
    pub(super) fn covers_resource(&self, resource_id: &str) -> bool {
        resource_id == self.binding.app_resource_id || self.revisions.contains_key(resource_id)
    }

    /// A stopped inventory is necessary, never proof against reactivation.
    pub(super) fn check_target(
        &self,
        target: &super::failover::api::TargetBinding,
        lifecycle_generation: u64,
        now_ms: u64,
        max_age_ms: u64,
    ) -> Option<&str> {
        let binding = &self.binding;
        if binding.app_resource_id != target.app_resource_id
            || binding.environment_resource_id != target.environment_resource_id
            || binding.installation_id != target.installation_id
            || binding.scope_id != target.scope_id
            || binding.lineage != target.lineage
            || binding.authority_store_id != target.authority_store_id
            || binding.authority_prefix != target.authority_prefix
            || binding.target_id != target.target_id
            || binding.route_receipt_digest != target.route_receipt_digest
            || binding.lifecycle_generation != lifecycle_generation
            || self.observations.is_empty()
            || self.observations.iter().any(|(_, read)| {
                read.started_ms < now_ms.saturating_sub(max_age_ms) || read.finished_ms > now_ms
            })
        {
            return None;
        }
        Some(&self.evidence_digest)
    }
}

/// Revision provisioning states that are not a transition in progress.
const SETTLED_PROVISIONING: [&str; 3] = ["Provisioned", "Deprovisioned", "Failed"];

/// Retained reads, which must be sequential and all fall inside
/// `[now - max_age, now]`.
struct Evidence {
    observations: Vec<(String, FenceRead)>,
    last_ms: u64,
    now_ms: u64,
}

fn app_uri(app: &str) -> String {
    format!("{BASE}{app}?api-version={API_VERSION}")
}

fn collection_uri(app: &str) -> String {
    format!("{BASE}{app}/revisions?api-version={API_VERSION}")
}

fn revision_uri(id: &str) -> String {
    format!("{BASE}{id}?api-version={API_VERSION}")
}

impl Evidence {
    fn read_json(
        &mut self,
        port: &mut impl AuthenticatedFenceReads,
        uri: &str,
    ) -> Result<Value, ProofError> {
        let read = port.read(uri)?;
        if read.started_ms < self.last_ms
            || read.started_ms > read.finished_ms
            || read.finished_ms > self.now_ms
        {
            return Err(ProofError::Stale);
        }
        if read.body.len() > BODY_MAX {
            return Err(ProofError::Invalid);
        }
        let UniqueJson(value) =
            serde_json::from_slice(&read.body).map_err(|_| ProofError::Invalid)?;
        if !value.is_object() || value.get("error").is_some() {
            return Err(ProofError::Invalid);
        }
        self.last_ms = read.finished_ms;
        self.observations.push((uri.into(), read));
        Ok(value)
    }
}

fn check_app(value: &Value, binding: &FenceBinding) -> Result<(), ProofError> {
    let mode: RevisionMode =
        serde_json::from_value(value["properties"]["configuration"]["activeRevisionsMode"].clone())
            .map_err(|_| ProofError::Invalid)?;
    if value["id"].as_str() != Some(&binding.app_resource_id)
        || value["properties"]["environmentId"].as_str() != Some(&binding.environment_resource_id)
        || binding.app_created_at.is_empty()
        || value["systemData"]["createdAt"].as_str() != Some(&binding.app_created_at)
        || mode != binding.revision_mode
    {
        return Err(ProofError::BindingMismatch);
    }
    Ok(())
}

fn check_revision(value: &Value, app: &str) -> Result<String, ProofError> {
    let id = value["id"].as_str().ok_or(ProofError::Invalid)?;
    let name = value["name"].as_str().ok_or(ProofError::Invalid)?;
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        || id != format!("{app}/revisions/{name}")
    {
        return Err(ProofError::BindingMismatch);
    }
    let properties = &value["properties"];
    let active = properties["active"].as_bool().ok_or(ProofError::Invalid)?;
    let replicas = properties["replicas"].as_u64().ok_or(ProofError::Invalid)?;
    // Corroboration only: a Stopped state never substitutes for the explicit
    // fields above, but any other or missing state refuses.
    let running = properties["runningState"]
        .as_str()
        .ok_or(ProofError::Invalid)?;
    if active || replicas != 0 || running != "Stopped" {
        return Err(ProofError::NotStopped);
    }
    match properties.get("trafficWeight") {
        None => {}
        Some(weight) if weight.as_u64() == Some(0) => {}
        Some(weight) if weight.is_number() => return Err(ProofError::NotStopped),
        Some(_) => return Err(ProofError::Invalid),
    }
    match properties.get("provisioningState") {
        None => {}
        Some(Value::String(state)) if SETTLED_PROVISIONING.contains(&state.as_str()) => {}
        Some(Value::String(_)) => return Err(ProofError::NotStopped),
        Some(_) => return Err(ProofError::Invalid),
    }
    Ok(id.into())
}

/// The app's latest revisions must be in the enumerated inventory, so a
/// revision missing from the list cannot escape the per-revision checks.
fn check_latest(app: &Value, revisions: &BTreeMap<String, Value>) -> Result<(), ProofError> {
    let id = app["id"].as_str().ok_or(ProofError::Invalid)?;
    for (field, required) in [
        ("latestRevisionName", true),
        ("latestReadyRevisionName", false),
    ] {
        match app["properties"].get(field) {
            None | Some(Value::Null) if !required => {}
            Some(Value::String(name)) if name.is_empty() && !required => {}
            Some(Value::String(name)) if !name.is_empty() => {
                if !revisions.contains_key(&format!("{id}/revisions/{name}")) {
                    return Err(ProofError::Drift);
                }
            }
            _ => return Err(ProofError::Invalid),
        }
    }
    Ok(())
}

fn check_continuation(uri: &str, app: &str) -> Result<String, ProofError> {
    let collection = format!("{BASE}{app}/revisions");
    // Compare the raw path too: URL normalization must not hide a dot segment,
    // escape, credentials, alternate app, port, or fragment.
    if uri.split('?').next() != Some(collection.as_str()) {
        return Err(ProofError::Continuation);
    }
    let url = reqwest::Url::parse(uri).map_err(|_| ProofError::Continuation)?;
    if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return Err(ProofError::Continuation);
    }
    let mut keys = BTreeSet::new();
    let mut version = false;
    for (key, value) in url.query_pairs() {
        if !keys.insert(key.to_string()) {
            return Err(ProofError::Continuation);
        }
        match key.as_ref() {
            "api-version" if value == API_VERSION => version = true,
            "$skipToken"
                if !value.is_empty()
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_=".contains(&byte)) => {}
            _ => return Err(ProofError::Continuation),
        }
    }
    if !version {
        return Err(ProofError::Continuation);
    }
    let mut pairs: Vec<_> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    pairs.sort();
    Ok(format!("{collection}?{pairs:?}"))
}

fn inventory(
    port: &mut impl AuthenticatedFenceReads,
    binding: &FenceBinding,
    evidence: &mut Evidence,
) -> Result<BTreeMap<String, Value>, ProofError> {
    let mut uri = collection_uri(&binding.app_resource_id);
    let mut seen = BTreeSet::new();
    let mut revisions = BTreeMap::new();
    for _ in 0..MAX_PAGES {
        let canonical = check_continuation(&uri, &binding.app_resource_id)?;
        if !seen.insert(canonical) {
            return Err(ProofError::Continuation);
        }
        let page = evidence.read_json(port, &uri)?;
        let values = page["value"].as_array().ok_or(ProofError::Invalid)?;
        for value in values {
            let id = check_revision(value, &binding.app_resource_id)?;
            if revisions.insert(id, value.clone()).is_some() {
                return Err(ProofError::Invalid);
            }
        }
        match page.get("nextLink") {
            None | Some(Value::Null) => {
                if revisions.is_empty() {
                    return Err(ProofError::Invalid);
                }
                return Ok(revisions);
            }
            Some(Value::String(next)) if !next.is_empty() => uri = next.clone(),
            _ => return Err(ProofError::Continuation),
        }
    }
    Err(ProofError::Continuation)
}

#[cfg(test)]
impl WriterFenceProof {
    /// Fixture evidence only, not a qualified reactivation-exclusion proof.
    /// Every read must lie within `[now_ms - max_age_ms, now_ms]`.
    fn from_recorded_reads(
        port: &mut impl AuthenticatedFenceReads,
        expected: &FenceBinding,
        now_ms: u64,
        max_age_ms: u64,
    ) -> Result<Self, ProofError> {
        if port.authority_binding()? != *expected {
            return Err(ProofError::BindingMismatch);
        }
        let mut evidence = Evidence {
            observations: Vec::new(),
            last_ms: now_ms.saturating_sub(max_age_ms),
            now_ms,
        };
        let uri = app_uri(&expected.app_resource_id);
        let app = evidence.read_json(port, &uri)?;
        check_app(&app, expected)?;
        let revisions = inventory(port, expected, &mut evidence)?;
        check_latest(&app, &revisions)?;
        for (id, listed) in &revisions {
            let direct = evidence.read_json(port, &revision_uri(id))?;
            check_revision(&direct, &expected.app_resource_id)?;
            if direct != *listed {
                return Err(ProofError::Drift);
            }
        }
        if inventory(port, expected, &mut evidence)? != revisions {
            return Err(ProofError::Drift);
        }
        let repeated_app = evidence.read_json(port, &uri)?;
        check_app(&repeated_app, expected)?;
        if repeated_app != app || port.authority_binding()? != *expected {
            return Err(ProofError::Drift);
        }
        let observations = evidence.observations;
        let bytes =
            serde_json::to_vec(&(expected, &observations)).map_err(|_| ProofError::Invalid)?;
        Ok(Self {
            binding: expected.clone(),
            revisions,
            observations,
            evidence_digest: format!("{:x}", Sha256::digest(bytes)),
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::VecDeque;

    use super::*;
    use serde_json::{Value, json};

    const APP: &str =
        "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer";
    const ENVIRONMENT: &str =
        "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env";

    const NOW: u64 = 1_000_000;
    const MAX_AGE: u64 = 1_000;

    struct RecordedReads {
        binding: FenceBinding,
        responses: VecDeque<(String, Vec<u8>)>,
        reads: Vec<String>,
        clock: u64,
        timing: BTreeMap<usize, (u64, u64)>,
    }

    impl AuthenticatedFenceReads for RecordedReads {
        fn authority_binding(&mut self) -> Result<FenceBinding, ProofError> {
            Ok(self.binding.clone())
        }

        fn read(&mut self, resource: &str) -> Result<FenceRead, ProofError> {
            let index = self.reads.len();
            self.reads.push(resource.into());
            let (expected, body) = self.responses.pop_front().ok_or(ProofError::Unavailable)?;
            assert_eq!(resource, expected);
            let default = (self.clock, self.clock + 1);
            self.clock += 1;
            let (started_ms, finished_ms) = self.timing.get(&index).copied().unwrap_or(default);
            Ok(FenceRead {
                body,
                started_ms,
                finished_ms,
            })
        }
    }

    fn prove(
        reads: &mut RecordedReads,
        expected: &FenceBinding,
    ) -> Result<WriterFenceProof, ProofError> {
        WriterFenceProof::from_recorded_reads(reads, expected, NOW, MAX_AGE)
    }

    fn binding() -> FenceBinding {
        FenceBinding {
            app_resource_id: APP.into(),
            environment_resource_id: ENVIRONMENT.into(),
            app_created_at: "2026-11-18T00:00:00Z".into(),
            installation_id: "installation".into(),
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
            authority_store_id: "store".into(),
            authority_prefix: "authority/".into(),
            target_id: "dedicated".into(),
            route_receipt_digest: "a".repeat(64),
            lifecycle_generation: 7,
            revision_mode: RevisionMode::Multiple,
        }
    }

    fn app() -> Value {
        json!({
            "id": APP,
            "systemData": {"createdAt": "2026-11-18T00:00:00Z"},
            "properties": {
                "environmentId": ENVIRONMENT,
                "configuration": {"activeRevisionsMode": "Multiple"},
                "latestRevisionName": "writer--one",
                "latestReadyRevisionName": "writer--one"
            }
        })
    }

    fn revision(name: &str) -> Value {
        json!({
            "id": format!("{APP}/revisions/{name}"),
            "name": name,
            "properties": {
                "active": false,
                "replicas": 0,
                "runningState": "Stopped",
                "trafficWeight": 0,
                "provisioningState": "Provisioned"
            }
        })
    }

    fn recorded(pages: Vec<Value>, direct: Vec<Value>, repeated: Vec<Value>) -> RecordedReads {
        let mut responses = VecDeque::new();
        let mut push = |uri: String, value: Value| {
            responses.push_back((uri, serde_json::to_vec(&value).unwrap()));
        };
        push(app_uri(APP), app());
        for sequence in [&pages, &repeated] {
            for (index, page) in sequence.iter().enumerate() {
                let uri = if index == 0 {
                    collection_uri(APP)
                } else {
                    sequence[index - 1]["nextLink"].as_str().unwrap().into()
                };
                push(uri, page.clone());
            }
            if std::ptr::eq(sequence, &pages) {
                for value in &direct {
                    push(revision_uri(value["id"].as_str().unwrap()), value.clone());
                }
            }
        }
        push(app_uri(APP), app());
        RecordedReads {
            binding: binding(),
            responses,
            reads: Vec::new(),
            clock: NOW - 100,
            timing: BTreeMap::new(),
        }
    }

    fn single(value: Value) -> RecordedReads {
        let page = json!({"value": [value.clone()]});
        recorded(vec![page.clone()], vec![value], vec![page])
    }

    pub(in crate::server) fn stopped_fixture(
        target: &crate::server::failover::api::TargetBinding,
        generation: u64,
        now_ms: u64,
    ) -> WriterFenceProof {
        let mut reads = single(revision("writer--one"));
        let binding = FenceBinding {
            app_resource_id: target.app_resource_id.clone(),
            environment_resource_id: target.environment_resource_id.clone(),
            installation_id: target.installation_id.clone(),
            scope_id: target.scope_id.clone(),
            lineage: target.lineage.clone(),
            authority_store_id: target.authority_store_id.clone(),
            authority_prefix: target.authority_prefix.clone(),
            target_id: target.target_id.clone(),
            route_receipt_digest: target.route_receipt_digest.clone(),
            lifecycle_generation: generation,
            ..binding()
        };
        // The shared recording contains the exact fixture app and environment.
        assert_eq!(binding.app_resource_id, APP);
        assert_eq!(binding.environment_resource_id, ENVIRONMENT);
        reads.binding = binding.clone();
        reads.clock = now_ms - 100;
        WriterFenceProof::from_recorded_reads(&mut reads, &binding, now_ms, MAX_AGE).unwrap()
    }

    #[test]
    fn writer_fence_requires_exact_app_and_authority_binding() {
        for change in 0..6 {
            let mut reads = single(revision("writer--one"));
            let mut expected = binding();
            match change {
                0 => expected.app_resource_id.push_str("-other"),
                1 => expected.authority_prefix.push_str("other/"),
                2 => expected.lineage.push('0'),
                3 => expected.authority_store_id.push_str("-other"),
                4 => expected.lifecycle_generation += 1,
                _ => expected.environment_resource_id.push_str("-other"),
            }
            assert_eq!(
                prove(&mut reads, &expected),
                Err(ProofError::BindingMismatch)
            );
            assert!(reads.reads.is_empty());
        }
        for field in ["id", "incarnation", "environment"] {
            let mut reads = single(revision("writer--one"));
            let mut metadata = app();
            match field {
                "id" => metadata["id"] = json!(format!("{APP}-other")),
                "incarnation" => metadata["systemData"]["createdAt"] = json!("new-incarnation"),
                _ => metadata["properties"]["environmentId"] = json!("other-environment"),
            }
            reads.responses[0].1 = serde_json::to_vec(&metadata).unwrap();
            assert_eq!(
                prove(&mut reads, &binding()),
                Err(ProofError::BindingMismatch)
            );
        }
        let mut wrong_revision = revision("writer--one");
        wrong_revision["id"] = json!(format!("{APP}-other/revisions/writer--one"));
        let mut reads = single(wrong_revision);
        assert!(prove(&mut reads, &binding()).is_err());
    }

    #[test]
    fn writer_fence_reads_all_pages_and_direct_revisions() {
        let next = format!("{}&$skipToken=page2", collection_uri(APP));
        let pages = vec![
            json!({"value": [revision("writer--one")], "nextLink": next}),
            json!({"value": [revision("writer--two")]}),
        ];
        let mut reads = recorded(
            pages.clone(),
            vec![revision("writer--one"), revision("writer--two")],
            pages,
        );
        let proof = prove(&mut reads, &binding()).unwrap();
        assert_eq!(proof.revisions.len(), 2);
        assert_eq!(proof.binding, binding());
        assert_eq!(proof.observations.len(), 8);
        assert_eq!(proof.evidence_digest.len(), 64);
        assert!(reads.responses.is_empty());
        assert_eq!(reads.reads.iter().filter(|uri| **uri == next).count(), 2);
        for name in ["writer--one", "writer--two"] {
            assert!(
                reads
                    .reads
                    .contains(&revision_uri(&format!("{APP}/revisions/{name}")))
            );
        }
    }

    #[test]
    fn writer_fence_rejects_cross_app_next_link_and_cycles() {
        for next in [
            collection_uri(&format!("{APP}-other")),
            collection_uri(APP),
            format!("https://evil.invalid{APP}/revisions?api-version={API_VERSION}"),
            format!("{}&$skipToken=../other", collection_uri(APP)),
            format!("https://management.azure.com{APP}/revisions/other?api-version={API_VERSION}"),
        ] {
            let pages = vec![json!({"value": [revision("writer--one")], "nextLink": next})];
            let mut reads = recorded(pages.clone(), vec![], pages);
            assert!(prove(&mut reads, &binding()).is_err());
            assert_eq!(
                reads.reads.len(),
                2,
                "must refuse before following a bad continuation"
            );
        }
    }

    #[test]
    fn writer_fence_rejects_missing_null_string_or_fractional_replicas() {
        for replicas in [
            None,
            Some(Value::Null),
            Some(json!("0")),
            Some(json!(0.0)),
            Some(json!(0.5)),
            Some(json!(-1)),
        ] {
            let mut value = revision("writer--one");
            if let Some(replicas) = replicas {
                value["properties"]["replicas"] = replicas;
            } else {
                value["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("replicas");
            }
            let mut reads = single(value);
            assert_eq!(prove(&mut reads, &binding()), Err(ProofError::Invalid));
        }
        let mut reads = single(revision("writer--one"));
        let raw = String::from_utf8(reads.responses[1].1.clone()).unwrap();
        reads.responses[1].1 = raw
            .replace("\"replicas\":0", "\"replicas\":1,\"replicas\":0")
            .into_bytes();
        assert_eq!(prove(&mut reads, &binding()), Err(ProofError::Invalid));
    }

    #[test]
    fn writer_fence_requires_inactive_and_explicit_zero_on_every_revision() {
        for (active, replicas) in [(true, 0), (false, 1), (true, 1)] {
            let mut second = revision("writer--two");
            second["properties"]["active"] = json!(active);
            second["properties"]["replicas"] = json!(replicas);
            let page = json!({"value": [revision("writer--one"), second.clone()]});
            let mut reads = recorded(
                vec![page.clone()],
                vec![revision("writer--one"), second],
                vec![page],
            );
            assert_eq!(prove(&mut reads, &binding()), Err(ProofError::NotStopped));
        }
        let mut value = revision("writer--one");
        value["properties"]
            .as_object_mut()
            .unwrap()
            .remove("runningState");
        assert_eq!(
            prove(&mut single(value), &binding()),
            Err(ProofError::Invalid)
        );
        for (field, value, error) in [
            ("runningState", json!("Running"), ProofError::NotStopped),
            ("runningState", json!("Activating"), ProofError::NotStopped),
            ("runningState", Value::Null, ProofError::Invalid),
            ("trafficWeight", json!(100), ProofError::NotStopped),
            ("trafficWeight", json!("0"), ProofError::Invalid),
            (
                "provisioningState",
                json!("Provisioning"),
                ProofError::NotStopped,
            ),
            (
                "provisioningState",
                json!("Deprovisioning"),
                ProofError::NotStopped,
            ),
            ("provisioningState", json!(1), ProofError::Invalid),
        ] {
            let mut contradicted = revision("writer--one");
            contradicted["properties"][field] = value;
            assert_eq!(
                prove(&mut single(contradicted), &binding()),
                Err(error),
                "{field}"
            );
        }
        let mut minimal = revision("writer--one");
        let properties = minimal["properties"].as_object_mut().unwrap();
        properties.remove("trafficWeight");
        properties.remove("provisioningState");
        assert!(prove(&mut single(minimal), &binding()).is_ok());
        let mut empty = recorded(vec![json!({"value": []})], vec![], vec![]);
        assert_eq!(prove(&mut empty, &binding()), Err(ProofError::Invalid));
    }

    #[test]
    fn writer_fence_refuses_list_direct_disagreement_and_inventory_drift() {
        let one = revision("writer--one");
        let page = json!({"value": [one.clone()]});
        let mut different = one.clone();
        different["properties"]["healthState"] = json!("Unhealthy");
        let mut reads = recorded(vec![page.clone()], vec![different], vec![page.clone()]);
        assert_eq!(prove(&mut reads, &binding()), Err(ProofError::Drift));
        for repeated in [
            json!({"value": [one.clone(), revision("writer--two")]}),
            json!({"value": []}),
            json!({"value": [one.clone(), one.clone()]}),
        ] {
            let mut reads = recorded(vec![page.clone()], vec![one.clone()], vec![repeated]);
            assert!(prove(&mut reads, &binding()).is_err());
        }
        let mut reads = single(one);
        let last = reads.responses.back_mut().unwrap();
        let mut changed = app();
        changed["systemData"]["createdAt"] = json!("recreated");
        last.1 = serde_json::to_vec(&changed).unwrap();
        assert_eq!(
            prove(&mut reads, &binding()),
            Err(ProofError::BindingMismatch)
        );
    }

    fn with_app(change: impl Fn(&mut Value)) -> RecordedReads {
        let mut reads = single(revision("writer--one"));
        let mut metadata = app();
        change(&mut metadata);
        let bytes = serde_json::to_vec(&metadata).unwrap();
        reads.responses[0].1 = bytes.clone();
        reads.responses.back_mut().unwrap().1 = bytes;
        reads
    }

    #[test]
    fn writer_fence_requires_latest_revisions_in_inventory() {
        for (field, value, error) in [
            (
                "latestRevisionName",
                Some(json!("writer--two")),
                ProofError::Drift,
            ),
            ("latestRevisionName", None, ProofError::Invalid),
            ("latestRevisionName", Some(Value::Null), ProofError::Invalid),
            ("latestRevisionName", Some(json!("")), ProofError::Invalid),
            ("latestRevisionName", Some(json!(1)), ProofError::Invalid),
            (
                "latestReadyRevisionName",
                Some(json!("writer--two")),
                ProofError::Drift,
            ),
            (
                "latestReadyRevisionName",
                Some(json!(1)),
                ProofError::Invalid,
            ),
        ] {
            let mut reads = with_app(|metadata| {
                let properties = metadata["properties"].as_object_mut().unwrap();
                match &value {
                    Some(value) => properties.insert(field.into(), value.clone()),
                    None => properties.remove(field),
                };
            });
            assert_eq!(
                prove(&mut reads, &binding()),
                Err(error),
                "{field}: {value:?}"
            );
        }
        for value in [None, Some(Value::Null), Some(json!(""))] {
            let mut reads = with_app(|metadata| {
                let properties = metadata["properties"].as_object_mut().unwrap();
                match &value {
                    Some(value) => {
                        properties.insert("latestReadyRevisionName".into(), value.clone())
                    }
                    None => properties.remove("latestReadyRevisionName"),
                };
            });
            assert!(prove(&mut reads, &binding()).is_ok(), "{value:?}");
        }
    }

    #[test]
    fn writer_fence_refuses_stale_future_or_overlapping_observations() {
        let mut reads = single(revision("writer--one"));
        reads.clock = NOW - MAX_AGE - 1;
        assert_eq!(prove(&mut reads, &binding()), Err(ProofError::Stale));
        assert_eq!(reads.reads.len(), 1);

        let mut reads = single(revision("writer--one"));
        reads.clock = NOW - MAX_AGE;
        let proof = prove(&mut reads, &binding()).unwrap();
        assert_eq!(proof.observations.len(), 5);
        assert_eq!(proof.observations[0].1.started_ms, NOW - MAX_AGE);
        assert_eq!(proof.observations[4].1.finished_ms, NOW - MAX_AGE + 5);

        for (index, timing) in [
            (4, (NOW, NOW + 1)),
            (1, (NOW - 50, NOW - 60)),
            (2, (NOW - 99, NOW - 97)),
        ] {
            let mut reads = single(revision("writer--one"));
            reads.timing.insert(index, timing);
            assert_eq!(
                prove(&mut reads, &binding()),
                Err(ProofError::Stale),
                "read {index}: {timing:?}"
            );
            assert_eq!(reads.reads.len(), index + 1, "no read after refusal");
        }
    }

    #[test]
    fn writer_fence_multiple_mode_probe_fixture_is_not_single_mode_qualification() {
        // Synthetic fixture of the reported probe shape, not live qualification evidence.
        let mut reads = single(revision("writer--one"));
        let proof = prove(&mut reads, &binding()).unwrap();
        assert_eq!(proof.binding.revision_mode, RevisionMode::Multiple);
        let mut single_binding = binding();
        single_binding.revision_mode = RevisionMode::Single;
        let mut reads = single(revision("writer--one"));
        reads.binding = single_binding.clone();
        assert_eq!(
            prove(&mut reads, &single_binding),
            Err(ProofError::BindingMismatch)
        );
    }
}
