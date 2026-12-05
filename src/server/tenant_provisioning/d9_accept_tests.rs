use super::*;
use crate::server::{
    cloud_backup::{Blob, Cond, StoreError, fake::Memory, sha_hex},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        self, AuthenticatedAcceptor, D9Candidate, Prerequisite, Runtime, S7Evidence, TaggedDigest,
        acceptance_key, decode_candidate, publish_acceptance, read_acceptance,
    },
    tenant_provisioning::no_reader_sources::C4Stage,
    writer_authority::image::capacity::CapacityFile,
};
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

const ROOT: &str = "control/tenant-operations/";
const EVIDENCE: &str = "evidence/";
const RG: &str =
    "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126";
const B_RECORD: &str = "control/tenant-operations/test-b-consumption";
type Events = Arc<Mutex<Vec<String>>>;

// serde_json's sorted Value maps are the product's restricted-profile encoding
// for these printable-ASCII, safe-unsigned fixtures.
fn encode(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(&serde_json::to_value(value).unwrap()).unwrap()
}

fn failure(code: &'static str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, format!("test refusal: {code}"))
}

struct LoggingStore {
    memory: Memory,
    role: &'static str,
    events: Events,
}

impl LoggingStore {
    fn new(role: &'static str, events: &Events) -> Self {
        Self {
            memory: Memory::default(),
            role,
            events: events.clone(),
        }
    }

    fn write(&self, verb: &str, name: &str) {
        self.events
            .lock()
            .unwrap()
            .push(format!("{}:{verb}:{name}", self.role));
    }
}

impl ObjectStore for LoggingStore {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        self.memory.get(name, max)
    }
    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        self.memory.download(name, out, max)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.write("put", name);
        self.memory.put(name, bytes, cond)
    }
    fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
        self.write("put_file", name);
        self.memory.put_file(name, path, cond)
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.write("delete", name);
        self.memory.delete(name)
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.memory.list(prefix)
    }
}

/// A store whose reads carry no native revision.
struct Revisionless<'a>(&'a dyn ObjectStore);

impl ObjectStore for Revisionless<'_> {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        let mut blob = self.0.get(name, max)?;
        blob.etag.clear();
        Ok(blob)
    }
    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
        self.0.download(name, out, max)
    }
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        self.0.put(name, bytes, cond)
    }
    fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
        self.0.put_file(name, path, cond)
    }
    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.0.delete(name)
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.0.list(prefix)
    }
}

fn scoped_candidate() -> D9Candidate {
    let mut candidate: D9Candidate =
        serde_json::from_value(qualification::tests::candidate()).unwrap();
    candidate.binding.resource_group_id = RG.into();
    candidate.binding.subscription_id = "82506e98-9fdb-41f5-ab67-031005041a26".into();
    for (workload, name) in [
        (&mut candidate.binding.principals.drv, "drv"),
        (&mut candidate.binding.principals.gw, "gw"),
        (&mut candidate.binding.principals.w0, "w0"),
    ] {
        workload.resource_id =
            format!("{RG}/providers/microsoft.managedidentity/userassignedidentities/{name}");
    }
    candidate
}

struct Live {
    candidate: D9Candidate,
    store: LoggingStore,
    artifacts: BTreeMap<String, Vec<u8>>,
    unavailable: Option<&'static str>,
}

impl Live {
    fn new(events: &Events) -> Self {
        let mut candidate = scoped_candidate();
        let measurement = b"retained measurement".to_vec();
        let file = encode(&json!({
            "schema": "vlite.writer-image-capacity/1",
            "writer_profile": "disposable-v1",
            "measurement_profile_id": "measured-s8",
            "measurement_sha256": sha_hex(&measurement),
            "platform": {
                "os": "linux", "architecture": "x86_64", "filesystem": "ext4",
                "binary_sha256": candidate.binding.binary_sha256,
            },
            "budget_bytes": 1000000, "overhead_bytes": 10, "free_reserve_bytes": 10,
            "restore_envelope": {
                "max_database_bytes": 10, "max_bundle_bytes": 10,
                "max_replay_segment_bytes": 10, "max_restored_bytes": 20,
                "additional_peak_bytes": 100, "additional_peak_inodes": 10,
            }
        }));
        let mut artifacts = BTreeMap::new();
        let mut retain = |bytes: Vec<u8>| {
            let digest = sha_hex(&bytes);
            let reference = ArtifactRef {
                name: format!("objects/{digest}"),
                raw_sha256: digest,
                byte_length: bytes.len() as u64,
                media_type: "application/json".into(),
                retention_revision: "protected-revision".into(),
            };
            artifacts.insert(reference.name.clone(), bytes);
            reference
        };
        candidate.capacity.file = retain(file);
        candidate.capacity.measurement = retain(measurement);
        candidate.capacity.approved_record = retain(b"accepted capacity".to_vec());
        candidate.s7.retained_result = retain(b"accepted S7 process evidence".to_vec());
        candidate.archive_target = retain(b"trusted target".to_vec());
        candidate.binding.phase1_plan = retain(b"phase one".to_vec());
        candidate.binding.phase2_plan = retain(b"phase two".to_vec());
        candidate.binding.principals.drv.incarnation = retain(b"drv".to_vec());
        candidate.binding.principals.gw.incarnation = retain(b"gw".to_vec());
        candidate.binding.principals.w0.incarnation = retain(b"w0".to_vec());
        for prerequisite in &mut candidate.prerequisites {
            prerequisite.evidence.artifact =
                retain(format!("{:?}", prerequisite.kind).into_bytes());
        }
        candidate.wp_b1.artifact = retain(b"seed authorization".to_vec());
        candidate.c4.foundation = retain(b"foundation".to_vec());
        candidate.c4.producer_policy_approval = retain(b"producer policy".to_vec());
        candidate.acceptor_policy = retain(b"acceptor policy".to_vec());
        Self {
            candidate,
            store: LoggingStore::new("operations", events),
            artifacts,
            unavailable: None,
        }
    }

    fn check(&self, source: &'static str) -> Result<(), ApiError> {
        if self.unavailable == Some(source) {
            Err(ApiError::new(
                StatusCode::CONFLICT,
                "qualification_missing",
                format!("test live refusal: {source}"),
            ))
        } else {
            Ok(())
        }
    }

    fn c4(&self, mismatch: bool, packet: &ArtifactRef) -> VerifiedCampaignC4 {
        let mut binding = self.candidate.c4.binding_digest.clone();
        if mismatch {
            binding.value = "a".repeat(64);
        }
        VerifiedCampaignC4::for_test(
            self.candidate.c4.foundation_digest.clone(),
            binding,
            TaggedDigest {
                algorithm: "sha256".into(),
                domain: "vlite.s8-c4-live/1".into(),
                value: packet.raw_sha256.clone(),
            },
            self.candidate.wp_b1.artifact.clone(),
            C4Stage::SeedPreflight {
                seed_intent: self.candidate.archive_target.clone(),
                seed_receipt: self.candidate.archive_target.clone(),
            },
        )
    }

    fn acceptor(&self) -> AuthenticatedAcceptor {
        AuthenticatedAcceptor {
            principal: self.candidate.binding.principals.drv.principal.clone(),
            authentication_kind: "entra-managed-identity".into(),
        }
    }
}

impl LiveBindings for Live {
    fn runtime(&self) -> Result<Runtime, ApiError> {
        self.check("runtime")?;
        Ok(Runtime {
            image_digest: self.candidate.binding.image_digest.clone(),
            binary_sha256: self.candidate.binding.binary_sha256.clone(),
            platform: self.candidate.binding.platform.clone(),
        })
    }
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError> {
        self.check("capacity")?;
        self.artifact(&self.candidate.capacity.file)
    }
    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError> {
        self.artifacts
            .get(&artifact.name)
            .cloned()
            .ok_or_else(|| failure("qualification_missing"))
    }
    fn now_unix_ms(&self) -> Result<u64, ApiError> {
        self.check("clock")?;
        Ok(1_700_000_100_000)
    }
    fn trusted_binding(&self) -> Result<CampaignBinding, ApiError> {
        self.check("context")?;
        Ok(self.candidate.binding.clone())
    }
    fn operations_store(&self) -> Result<(&dyn ObjectStore, &str), ApiError> {
        self.check("operations")?;
        Ok((&self.store, ROOT))
    }
    fn acceptance_provenance(
        &self,
        _: &CampaignBinding,
        _: &str,
        _: &[u8],
        _: &str,
    ) -> Result<(), ApiError> {
        self.check("retention")
    }
    fn authorize(&self, _: &D9Candidate, _: &AuthenticatedAcceptor) -> Result<(), ApiError> {
        self.check("authorization")
    }
    fn verify_target(&self, _: &D9Candidate) -> Result<(), ApiError> {
        self.check("target")
    }
    fn verify_prerequisite(&self, _: &CampaignBinding, _: &Prerequisite) -> Result<(), ApiError> {
        self.check("prerequisite")
    }
    fn verify_capacity(&self, _: &D9Candidate, _: &CapacityFile) -> Result<(), ApiError> {
        self.check("capacity approval")
    }
    fn verify_s7(&self, _: &CampaignBinding, _: &S7Evidence) -> Result<(), ApiError> {
        self.check("S7 approval")
    }
    fn verify_wp_b1(&self, _: &D9Candidate) -> Result<(), ApiError> {
        self.check("WP-B1 approval")
    }
}

struct Connection {
    evidence: LoggingStore,
    live: Live,
    events: Events,
    calls: AtomicUsize,
    claims_calls: AtomicUsize,
    assembly_calls: AtomicUsize,
    claims_error: bool,
    wrong_identity: Option<&'static str>,
    assembly_error: bool,
    b_error: bool,
    binding_mismatch: bool,
    assembled: Mutex<Vec<ArtifactRef>>,
}

impl Connection {
    fn new() -> Self {
        let events = Events::default();
        Self {
            evidence: LoggingStore::new("evidence", &events),
            live: Live::new(&events),
            events,
            calls: AtomicUsize::new(0),
            claims_calls: AtomicUsize::new(0),
            assembly_calls: AtomicUsize::new(0),
            claims_error: false,
            wrong_identity: None,
            assembly_error: false,
            b_error: false,
            binding_mismatch: false,
            assembled: Mutex::new(Vec::new()),
        }
    }

    fn retain(&self, bytes: &[u8]) -> ArtifactRef {
        let digest = sha_hex(bytes);
        let name = format!("objects/{digest}");
        let path = format!("{EVIDENCE}{name}");
        let revision = match self.evidence.memory.get(&path, 1024 * 1024) {
            Ok(blob) => {
                assert_eq!(blob.bytes, bytes);
                blob.etag
            }
            Err(StoreError::NotFound) => self
                .evidence
                .memory
                .put(&path, bytes, Cond::Create)
                .unwrap(),
            Err(error) => panic!("fixture retention failed: {error:?}"),
        };
        ArtifactRef {
            name,
            raw_sha256: digest,
            byte_length: bytes.len() as u64,
            media_type: "application/json".into(),
            retention_revision: revision,
        }
    }

    fn request(&self, n: u64) -> Value {
        let candidate = self.retain(&encode(&self.live.candidate));
        let packet = self.retain(&encode(&json!({"fresh_packet": n})));
        let (_, digest) = decode_candidate(&encode(&self.live.candidate)).unwrap();
        let key = acceptance_key(&self.live.candidate.binding).unwrap();
        json!({
            "schema": "vlite.s8-drv-request/1",
            "run_id": self.live.candidate.binding.run_id,
            "tenant_id": self.live.candidate.binding.scope.tenant_id,
            "binding_digest": self.live.candidate.c4.binding_digest,
            "step": "d9",
            "n": n,
            "values": {
                "candidate": candidate,
                "c4_packet": packet,
                "expected_candidate_digest": digest,
                "idempotency_key": key.strip_prefix("dd009-d9/acceptances/").unwrap()
                    .strip_suffix(".json").unwrap(),
            }
        })
    }

    fn save(&self, request: &Value) -> Vec<u8> {
        let bytes = drv_request::canonical(request).unwrap();
        self.evidence.memory.set_raw(
            &format!("{EVIDENCE}requests/v1/d9/{}.json", request["n"]),
            &bytes,
        );
        bytes
    }

    fn accept(&self, n: u64) -> Result<D9Acceptance, ApiError> {
        self.accepted(n).map(|accepted| accepted.acceptance)
    }

    fn accepted(&self, n: u64) -> Result<Accepted, ApiError> {
        accept(
            &D9Args {
                tenant: &self.live.candidate.binding.scope.tenant_id,
                n,
            },
            self,
        )
    }

    fn writes(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }

    fn assert_read_only(&self) {
        assert_eq!(self.writes(), Vec::<String>::new());
        assert_eq!(self.calls.load(Ordering::SeqCst), 0);
        assert!(self.live.store.memory.names().is_empty());
    }

    fn assert_no_acceptance(&self) {
        assert!(
            self.live
                .store
                .memory
                .names()
                .iter()
                .all(|n| !n.contains("dd009-d9/"))
        );
    }
}

impl D9Connection for Connection {
    fn evidence(&self) -> (&dyn ObjectStore, &str) {
        (&self.evidence, EVIDENCE)
    }
    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError> {
        self.claims_calls.fetch_add(1, Ordering::SeqCst);
        if self.claims_error {
            return Err(failure("claims_unavailable"));
        }
        let drv = &self.live.candidate.binding.principals.drv;
        let mut claims = ManagedIdentityClaims {
            directory_id: drv.principal.directory_id.clone(),
            object_id: drv.principal.object_id.clone(),
            client_id: drv.client_id.clone(),
        };
        match self.wrong_identity {
            Some("directory") => {
                claims.directory_id = self.live.candidate.binding.subscription_id.clone()
            }
            Some("object") => {
                claims.object_id = self
                    .live
                    .candidate
                    .binding
                    .principals
                    .gw
                    .principal
                    .object_id
                    .clone()
            }
            Some("client") => {
                claims.client_id = self.live.candidate.binding.principals.gw.client_id.clone()
            }
            None => {}
            _ => panic!("unknown identity mutation"),
        }
        Ok(claims)
    }
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        capacity: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError> {
        self.assembly_calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(binding, &self.live.candidate.binding);
        assert_eq!(foundation, &self.live.candidate.c4.foundation);
        assert_eq!(capacity, &self.live.candidate.capacity.file);
        self.assembled.lock().unwrap().push(live.clone());
        if self.assembly_error {
            return Err(failure("assembly_refused"));
        }
        Ok(Box::new(Invocation {
            connection: self,
            packet: live.clone(),
        }))
    }
}

struct Invocation<'a> {
    connection: &'a Connection,
    packet: ArtifactRef,
}

impl D9Invocation for Invocation<'_> {
    fn live(&self) -> &dyn LiveBindings {
        &self.connection.live
    }
    fn verify_seed_preflight(&self) -> Result<VerifiedCampaignC4, ApiError> {
        let c = self.connection;
        c.calls.fetch_add(1, Ordering::SeqCst);
        let revision = match c.live.store.get(B_RECORD, 1024) {
            Ok(blob) => Some(blob.etag),
            Err(StoreError::NotFound) => None,
            Err(error) => panic!("B fixture read failed: {error:?}"),
        };
        let condition = revision.as_deref().map_or(Cond::Create, Cond::Match);
        c.live
            .store
            .put(B_RECORD, self.packet.raw_sha256.as_bytes(), condition)
            .unwrap();
        if c.b_error {
            return Err(failure("b_refused"));
        }
        Ok(c.live.c4(c.binding_mismatch, &self.packet))
    }
}

fn assert_error(error: ApiError, code: &str, field: Option<&str>) {
    assert_eq!(error.status, StatusCode::CONFLICT);
    assert_eq!(error.code, code, "{}", error.message);
    if let Some(field) = field {
        assert!(error.message.contains(field), "{}", error.message);
    }
}

fn marker(n: u64) -> String {
    format!("{ROOT}requests/v1/consumed/d9/{n}.json")
}

fn first_two_writes(n: u64) -> Vec<String> {
    vec![
        format!("operations:put:{}", marker(n)),
        format!("operations:put:{B_RECORD}"),
    ]
}

#[test]
fn positive_publishes_real_acceptance_marker_and_global_write_order() {
    let c = Connection::new();
    let request = c.request(0);
    let bytes = c.save(&request);
    let accepted = c.accept(0).expect("real G publication through the verb");
    let (_, digest) = decode_candidate(&encode(&c.live.candidate)).unwrap();
    assert_eq!(accepted.candidate_digest, digest);
    assert_eq!(accepted.candidate, c.live.candidate);
    assert_eq!(accepted.acceptor.principal, c.live.acceptor().principal);
    assert_eq!(
        accepted,
        read_acceptance(&c.live.store, ROOT, &c.live.candidate.binding).unwrap()
    );
    let packet: ArtifactRef =
        serde_json::from_value(request["values"]["c4_packet"].clone()).unwrap();
    assert_eq!(
        accepted,
        publish_acceptance(
            &c.live.store,
            ROOT,
            &c.live.candidate,
            &c.live.acceptor(),
            &c.live.c4(false, &packet),
            &c.live,
        )
        .unwrap()
    );
    let marker: Value =
        serde_json::from_slice(&c.live.store.memory.raw(&marker(0)).unwrap()).unwrap();
    assert_eq!(marker["request_sha256"], sha_hex(&bytes));
    assert_eq!(marker["schema"], "vlite.s8-drv-request-consumed/1");
    assert_eq!(marker["n"], 0);
    assert_eq!(marker["step"], "d9");
    assert_eq!(c.calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.claims_calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 1);
    assert_eq!(*c.assembled.lock().unwrap(), vec![packet]);
    let mut expected = first_two_writes(0);
    expected.push(format!(
        "operations:put:{ROOT}dd009-d9/{}",
        accepted.publication_verification.name
    ));
    expected.push(format!(
        "operations:put:{ROOT}{}",
        acceptance_key(&c.live.candidate.binding).unwrap()
    ));
    assert_eq!(c.writes(), expected);
}

fn anchor_mismatch(pointer: &str, value: Value, field: &str) {
    let c = Connection::new();
    let mut request = c.request(0);
    *request.pointer_mut(pointer).unwrap() = value;
    c.save(&request);
    assert_error(
        c.accept(0).unwrap_err(),
        "drv_request_mismatch",
        Some(field),
    );
    c.assert_read_only();
    assert_eq!(c.claims_calls.load(Ordering::SeqCst), 0);
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn anchor_candidate_tenant() {
    let c = Connection::new();
    let mut request = c.request(0);
    let mut candidate = c.live.candidate.clone();
    candidate.binding.scope.tenant_id = "1".repeat(32);
    request["values"]["candidate"] = serde_json::to_value(c.retain(&encode(&candidate))).unwrap();
    c.save(&request);
    assert_error(
        c.accept(0).unwrap_err(),
        "drv_request_mismatch",
        Some("tenant_id"),
    );
    c.assert_read_only();
    assert_eq!(c.claims_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn anchor_run_id() {
    anchor_mismatch("/run_id", json!("abcdef012345"), "run_id");
}

#[test]
fn anchor_binding_digest() {
    anchor_mismatch(
        "/binding_digest/value",
        json!("a".repeat(64)),
        "binding_digest",
    );
}

#[test]
fn anchor_expected_candidate_digest() {
    anchor_mismatch(
        "/values/expected_candidate_digest/value",
        json!("a".repeat(64)),
        "expected_candidate_digest",
    );
}

#[test]
fn anchor_idempotency_key() {
    anchor_mismatch(
        "/values/idempotency_key",
        json!("a".repeat(64)),
        "idempotency_key",
    );
}

#[test]
fn candidate_artifact_faults_are_read_only() {
    for fault in [
        "missing",
        "etag",
        "bytes",
        "length",
        "noncanonical",
        "unknown",
    ] {
        let c = Connection::new();
        let mut request = c.request(0);
        let reference = &request["values"]["candidate"];
        let name = format!("{EVIDENCE}{}", reference["name"].as_str().unwrap());
        let error_code = match fault {
            "missing" => {
                c.evidence.memory.remove(&name);
                "drv_request_invalid"
            }
            "etag" => {
                request["values"]["candidate"]["retention_revision"] = json!("wrong-revision");
                "drv_request_invalid"
            }
            "bytes" => {
                let mut bytes = c.evidence.memory.raw(&name).unwrap();
                bytes[0] = b'[';
                let old = reference["retention_revision"].as_str().unwrap();
                let revision = c
                    .evidence
                    .memory
                    .put(&name, &bytes, Cond::Match(old))
                    .unwrap();
                request["values"]["candidate"]["retention_revision"] = json!(revision);
                "drv_request_invalid"
            }
            "length" => {
                let length = reference["byte_length"].as_u64().unwrap() + 1;
                request["values"]["candidate"]["byte_length"] = json!(length);
                "drv_request_invalid"
            }
            "noncanonical" => {
                let mut bytes = encode(&c.live.candidate);
                bytes.push(b'\n');
                request["values"]["candidate"] = serde_json::to_value(c.retain(&bytes)).unwrap();
                "qualification_missing"
            }
            "unknown" => {
                let mut candidate = serde_json::to_value(&c.live.candidate).unwrap();
                candidate["unknown"] = json!(1);
                request["values"]["candidate"] =
                    serde_json::to_value(c.retain(&encode(&candidate))).unwrap();
                "qualification_missing"
            }
            _ => unreachable!(),
        };
        c.save(&request);
        assert_error(c.accept(0).unwrap_err(), error_code, None);
        c.assert_read_only();
        assert_eq!(c.claims_calls.load(Ordering::SeqCst), 0, "{fault}");
    }
}

#[test]
fn claims_refusal_passes_through_without_writes() {
    let mut c = Connection::new();
    c.claims_error = true;
    c.save(&c.request(0));
    let error = c.accept(0).unwrap_err();
    assert_error(error.clone(), "claims_unavailable", None);
    assert_eq!(error.message, failure("claims_unavailable").message);
    c.assert_read_only();
    assert_eq!(c.claims_calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn non_drv_claims_are_refused_before_assembly_or_writes() {
    for field in ["directory", "object", "client"] {
        let mut c = Connection::new();
        c.wrong_identity = Some(field);
        c.save(&c.request(0));
        let error = c.accept(0).unwrap_err();
        assert_error(error.clone(), "qualification_missing", None);
        assert!(
            error
                .message
                .starts_with("DD-009 D9 v1 acceptor_from_claims: ")
        );
        c.assert_read_only();
        assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 0, "{field}");
    }
}

#[test]
fn assembly_refusal_passes_through_before_marker() {
    let mut c = Connection::new();
    c.assembly_error = true;
    c.save(&c.request(0));
    let error = c.accept(0).unwrap_err();
    assert_error(error.clone(), "assembly_refused", None);
    assert_eq!(error.message, failure("assembly_refused").message);
    c.assert_read_only();
    assert_eq!(c.claims_calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn operations_store_refusal_precedes_marker() {
    let mut c = Connection::new();
    c.live.unavailable = Some("operations");
    c.save(&c.request(0));
    assert_error(
        c.accept(0).unwrap_err(),
        "qualification_missing",
        Some("operations"),
    );
    c.assert_read_only();
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 1);
}

#[test]
fn existing_marker_stops_before_b_and_acceptance() {
    let c = Connection::new();
    c.save(&c.request(0));
    c.live.store.memory.set_raw(&marker(0), b"already consumed");
    assert_error(c.accept(0).unwrap_err(), "drv_request_consumed", None);
    assert_eq!(c.calls.load(Ordering::SeqCst), 0);
    assert_eq!(c.writes(), vec![format!("operations:put:{}", marker(0))]);
    c.assert_no_acceptance();
}

#[test]
fn b_verified_binding_mismatch_follows_marker_and_b_without_g_writes() {
    let mut c = Connection::new();
    c.binding_mismatch = true;
    c.save(&c.request(0));
    assert_error(
        c.accept(0).unwrap_err(),
        "drv_request_mismatch",
        Some("binding_digest"),
    );
    assert_eq!(c.calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.writes(), first_two_writes(0));
    c.assert_no_acceptance();
}

#[test]
fn b_refusal_passes_through_after_marker() {
    let mut c = Connection::new();
    c.b_error = true;
    c.save(&c.request(0));
    let error = c.accept(0).unwrap_err();
    assert_error(error.clone(), "b_refused", None);
    assert_eq!(error.message, failure("b_refused").message);
    assert_eq!(c.writes(), first_two_writes(0));
    c.assert_no_acceptance();
}

#[test]
fn g_authorization_refusal_passes_through_after_marker_and_b() {
    let mut c = Connection::new();
    c.live.unavailable = Some("authorization");
    c.save(&c.request(0));
    let expected = c.live.check("authorization").unwrap_err();
    let error = c.accept(0).unwrap_err();
    assert_error(error.clone(), "qualification_missing", None);
    assert_eq!(error.message, expected.message);
    assert_eq!(c.calls.load(Ordering::SeqCst), 1);
    assert_eq!(c.writes(), first_two_writes(0));
    c.assert_no_acceptance();
}

#[test]
fn retry_next_n_and_fresh_packet_adopts_original_acceptance() {
    let c = Connection::new();
    let first = c.request(0);
    c.save(&first);
    let accepted = c.accept(0).unwrap();
    let initial_writes = c.writes();
    let retry = c.request(1);
    assert_eq!(first["values"]["candidate"], retry["values"]["candidate"]);
    assert_ne!(first["values"]["c4_packet"], retry["values"]["c4_packet"]);
    c.save(&retry);
    assert_eq!(c.accept(1).unwrap(), accepted);
    assert_eq!(c.calls.load(Ordering::SeqCst), 2);
    assert_eq!(c.assembly_calls.load(Ordering::SeqCst), 2);
    let mut expected = initial_writes;
    expected.extend(first_two_writes(1));
    assert_eq!(c.writes(), expected);
    let packets = c.assembled.lock().unwrap();
    assert_eq!(packets.len(), 2);
    assert_ne!(packets[0], packets[1]);
}

#[test]
fn decoder_digest_matches_framed_candidate_hash_and_real_publication() {
    let c = Connection::new();
    let bytes = encode(&c.live.candidate);
    let (candidate, digest) = decode_candidate(&bytes).unwrap();
    assert_eq!(candidate, c.live.candidate);
    let domain = b"vlite.dd009-d9-candidate/1";
    let framed = [
        (domain.len() as u64).to_be_bytes().as_slice(),
        domain,
        (bytes.len() as u64).to_be_bytes().as_slice(),
        &bytes,
    ]
    .concat();
    assert_eq!(digest.algorithm, "sha256");
    assert_eq!(digest.domain, "vlite.dd009-d9-candidate/1");
    assert_eq!(digest.value, sha_hex(&framed));
    let packet = c.retain(b"{}");
    let accepted = publish_acceptance(
        &c.live.store,
        ROOT,
        &candidate,
        &c.live.acceptor(),
        &c.live.c4(false, &packet),
        &c.live,
    )
    .unwrap();
    assert_eq!(accepted.candidate_digest, digest);
}

#[test]
fn decoder_refuses_whitespace_reordering_unknown_duplicate_and_oversize() {
    let c = Connection::new();
    let bytes = encode(&c.live.candidate);
    let text = String::from_utf8(bytes.clone()).unwrap();
    let mut unknown = serde_json::to_value(&c.live.candidate).unwrap();
    unknown["unknown"] = json!(1);
    let mut nested_unknown = serde_json::to_value(&c.live.candidate).unwrap();
    nested_unknown["binding"]["unknown"] = json!(1);
    let mut reordered = serde_json::to_value(&c.live.candidate)
        .unwrap()
        .as_object()
        .unwrap()
        .iter()
        .rev()
        .map(|(key, value)| format!("{}:{}", serde_json::to_string(key).unwrap(), value))
        .collect::<Vec<_>>()
        .join(",");
    reordered.insert(0, '{');
    reordered.push('}');
    for (what, bad) in [
        ("whitespace", format!(" {text}").into_bytes()),
        ("reordered", reordered.into_bytes()),
        ("unknown", encode(&unknown)),
        ("nested unknown", encode(&nested_unknown)),
        (
            "duplicate",
            text.replacen('{', "{\"schema\":\"vlite.dd009-d9-candidate/1\",", 1)
                .into_bytes(),
        ),
        (
            "nested duplicate",
            text.replacen(
                "\"binding\":{",
                "\"binding\":{\"run_id\":\"0123456789ab\",",
                1,
            )
            .into_bytes(),
        ),
        ("oversize", vec![b' '; 1024 * 1024 + 1]),
    ] {
        assert_ne!(bad, bytes, "{what} must change the bytes");
        assert_error(
            decode_candidate(&bad).unwrap_err(),
            "qualification_missing",
            None,
        );
        c.assert_read_only();
    }
}

/// The CLI tests' connection: `cli` takes what `connect` returns.
impl D9Connection for &Connection {
    fn evidence(&self) -> (&dyn ObjectStore, &str) {
        (**self).evidence()
    }
    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError> {
        (**self).claims()
    }
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        capacity: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError> {
        (**self).assemble(binding, foundation, live, capacity)
    }
}

/// d9-accept's fixed args (the addendum's section A) for request `n`, with
/// the fixture's tenant and `admin` as the admin directory.
fn cli_args(c: &Connection, admin: &Path, n: &str) -> Vec<OsString> {
    [
        "--target-file",
        "control-target.json",
        "--object",
        "state.json",
        "--admin-dir",
        admin.to_str().unwrap(),
        "--authority-target-file",
        "archive-target.json",
        "--evidence-target-file",
        "evidence-target.json",
        "--tenant",
        &c.live.candidate.binding.scope.tenant_id,
        "--request",
        n,
    ]
    .iter()
    .map(OsString::from)
    .collect()
}

/// The one line `cli` wrote: its marker, which is its JSON's `schema`, and
/// its JSON, which is JCS (the canonical encoding of what it decodes to).
fn only_line(out: &[u8]) -> (String, Value) {
    let text = std::str::from_utf8(out).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert!(text.ends_with('\n') && lines.len() == 1, "{text}");
    let (marker, json) = lines[0].split_once(' ').unwrap();
    let value: Value = serde_json::from_str(json).unwrap();
    assert_eq!(json, serde_json::to_string(&value).unwrap());
    assert_eq!(value["schema"], marker);
    (marker.to_owned(), value)
}

/// Amendment 2, exit 0. `cli` connects for the files the fixed args name,
/// holding the admin directory's lock, and its one line is the accepted
/// line. It names the acceptance object as the operations store holds it
/// (name, ETag, raw SHA-256, length), with the acceptance's time, candidate
/// digest and tenant. The report is that JSON. A second request adopts the
/// acceptance, and its line names the same object.
#[test]
fn cli_prints_the_accepted_line_naming_the_stored_object() {
    let c = Connection::new();
    let admin = tempfile::tempdir().unwrap();
    c.save(&c.request(3));
    let mut out = Vec::new();
    let report = cli(
        &cli_args(&c, admin.path(), "3"),
        "usage",
        &mut out,
        |files: &DrvFiles| {
            let busy = super::super::admin::hold_admin_dir(admin.path(), "usage").unwrap_err();
            assert_eq!(busy.code, "admin_dir_busy");
            assert_eq!(files.control_target, Path::new("control-target.json"));
            assert_eq!(files.object, "state.json");
            assert_eq!(files.authority_target, Path::new("archive-target.json"));
            assert_eq!(files.evidence_target, Path::new("evidence-target.json"));
            assert!(files.control_key.is_none());
            assert!(files.authority_key.is_none() && files.evidence_key.is_none());
            Ok(&c)
        },
    )
    .unwrap();
    let (marker, line) = only_line(&out);
    assert_eq!(marker, ACCEPTED_MARKER);
    assert_eq!(report, line);
    let name = format!(
        "{ROOT}{}",
        acceptance_key(&c.live.candidate.binding).unwrap()
    );
    let stored = c.live.store.memory.get(&name, 1024 * 1024).unwrap();
    let acceptance = read_acceptance(&c.live.store, ROOT, &c.live.candidate.binding).unwrap();
    assert_eq!(
        line,
        json!({
            "accepted_at_unix_ms": acceptance.accepted_at_unix_ms,
            "byte_length": stored.bytes.len(),
            "candidate_digest": acceptance.candidate_digest,
            "etag": stored.etag,
            "name": name,
            "raw_sha256": sha_hex(&stored.bytes),
            "schema": ACCEPTED_MARKER,
            "tenant_id": c.live.candidate.binding.scope.tenant_id,
        })
    );
    c.save(&c.request(4));
    let mut adopted = Vec::new();
    cli(
        &cli_args(&c, admin.path(), "4"),
        "usage",
        &mut adopted,
        |_: &DrvFiles| Ok(&c),
    )
    .unwrap();
    assert_eq!(only_line(&adopted), (marker, line));
}

/// `cli` over `args`, which must refuse: its one line is the refused line,
/// with exactly `code`, `schema` and `status`, and its error starts with
/// the line's code.
fn refused_line<'a>(
    args: &[OsString],
    connect: impl FnOnce(&DrvFiles) -> Result<&'a Connection, ApiError>,
) -> (String, Value) {
    let mut out = Vec::new();
    let error = cli(args, "usage", &mut out, connect).unwrap_err();
    let (marker, line) = only_line(&out);
    assert_eq!(marker, REFUSED_MARKER);
    assert_eq!(line.as_object().unwrap().len(), 3, "{line}");
    let code = line["code"].as_str().unwrap();
    assert!(error.starts_with(&format!("{code}: ")), "{error}");
    (error, line)
}

/// Amendment 2, exit 1: every refusal prints the refused line, with its
/// code and status, and fails `<code>: <message>`. An argument's refusal is
/// 400 `invalid_arguments`, connects nothing and echoes no value: a
/// per-invocation flag, no `--request`, an `n` that is not one digit, an
/// uppercase tenant, an object outside the set protocol. A busy admin
/// directory is 409 `admin_dir_busy`, before any connection. A refused
/// connection, and a refusal of the verb (no request at `n`), keep their
/// own code and status.
#[test]
fn cli_prints_the_refused_line_for_every_refusal() {
    let c = Connection::new();
    let admin = tempfile::tempdir().unwrap();
    let never = |_: &DrvFiles| -> Result<&Connection, ApiError> { panic!("connected") };
    let args = |n: &str, edit: &dyn Fn(&mut Vec<OsString>)| {
        let mut args = cli_args(&c, admin.path(), n);
        edit(&mut args);
        args
    };
    let upper = "ABCDEF0123456789".repeat(2);
    for (what, args) in [
        (
            "a per-invocation flag",
            args("0", &|a| a.extend(["--request-file".into(), "x".into()])),
        ),
        ("no --request", args("0", &|a| a.truncate(a.len() - 2))),
        ("n of 10", args("10", &|_| {})),
        ("n as a letter", args("a", &|_| {})),
        (
            "an uppercase tenant",
            args("0", &|a| a[11] = upper.clone().into()),
        ),
        (
            "an object outside the set protocol",
            args("0", &|a| a[3] = "../state.json".into()),
        ),
    ] {
        let (error, line) = refused_line(&args, never);
        assert_eq!(
            line,
            json!({"code": "invalid_arguments", "schema": REFUSED_MARKER, "status": 400}),
            "{what}"
        );
        assert!(
            !error.contains(&upper) && !error.contains("10") && !error.contains("../"),
            "{what}: {error}"
        );
    }
    let held = super::super::admin::hold_admin_dir(admin.path(), "usage").unwrap();
    let (_, line) = refused_line(&args("0", &|_| {}), never);
    assert_eq!(
        line,
        json!({"code": "admin_dir_busy", "schema": REFUSED_MARKER, "status": 409})
    );
    drop(held);
    let (error, line) = refused_line(&args("0", &|_| {}), |_| {
        Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "cloud_store_unavailable",
            "test: not connected",
        ))
    });
    assert_eq!(
        line,
        json!({"code": "cloud_store_unavailable", "schema": REFUSED_MARKER, "status": 502})
    );
    assert_eq!(error, "cloud_store_unavailable: test: not connected");
    let (_, line) = refused_line(&args("0", &|_| {}), |_| Ok(&c));
    assert_eq!(
        line,
        json!({"code": "drv_request_missing", "schema": REFUSED_MARKER, "status": 409})
    );
    c.assert_read_only();
}

/// Amendment 2: exit 0 means the line was written. If stdout refuses it,
/// the verb fails `internal_error` (exit 1), though the acceptance is
/// published. A retry at the next `n` adopts it.
#[test]
fn cli_fails_when_the_accepted_line_cannot_be_written() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("closed"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let c = Connection::new();
    let admin = tempfile::tempdir().unwrap();
    c.save(&c.request(0));
    let error = cli(
        &cli_args(&c, admin.path(), "0"),
        "usage",
        &mut Closed,
        |_: &DrvFiles| Ok(&c),
    )
    .unwrap_err();
    assert!(error.starts_with("internal_error: "), "{error}");
    read_acceptance(&c.live.store, ROOT, &c.live.candidate.binding).unwrap();
}

/// The accepted line's object (amendment 2): the acceptance's stored bytes,
/// read back once more, with their ETag. Other bytes at its name, or another
/// operations root, refuse `qualification_missing`, even when that root holds
/// the same bytes.
#[test]
fn the_acceptance_object_is_read_back_byte_for_byte() {
    let c = Connection::new();
    c.save(&c.request(0));
    let Accepted { acceptance, object } = c.accepted(0).unwrap();
    assert_eq!(
        acceptance_object(&c.live.store, ROOT, &acceptance).unwrap(),
        object
    );
    let stored = c.live.store.memory.raw(&object.name).unwrap();
    assert_eq!(
        (object.raw_sha256.as_str(), object.byte_length),
        (sha_hex(&stored).as_str(), stored.len() as u64)
    );
    let refused = |root: &str| {
        let error = acceptance_object(&c.live.store, root, &acceptance).unwrap_err();
        assert_eq!(error.code, "qualification_missing", "{}", error.message);
        error.message
    };
    let other_root = "control/other-operations/";
    let key = object.name.strip_prefix(ROOT).unwrap();
    c.live
        .store
        .memory
        .set_raw(&format!("{other_root}{key}"), &stored);
    assert!(refused(other_root).contains("operations root differs from trusted campaign scope"));
    let error = acceptance_object(&Revisionless(&c.live.store), ROOT, &acceptance).unwrap_err();
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error
            .message
            .contains("D9 acceptance has no native revision;"),
        "{}",
        error.message
    );
    let mut other = stored.clone();
    other.push(b' ');
    c.live.store.memory.set_raw(&object.name, &other);
    assert!(refused(ROOT).contains("acceptance changed during read-back"));
}
