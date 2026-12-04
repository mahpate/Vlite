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
//! This implementation supplies the stage/page/scan/bypass shapes and
//! bounded integrity, canonicalization, ledger and single-use helpers, but
//! does not issue a [`VerifiedCampaignC4`]. The absent collector contract
//! prevents implementing the complete packet decoder without inventing wire
//! fields. Missing artifacts are Pending; intact artifacts remain Unsupported.
//!
//! Complete C4 proof issuance remains unsupported until the missing collector
//! contracts and trusted operations-store scope accessor are supplied.
#![allow(dead_code)]

use super::*;
use super::{
    no_readers_seam::{NoReadersAuthorizer, VerifiedNoReaders},
    seed::no_readers_authorization as b1,
};
use crate::server::{
    cloud_backup::{Sets, Target},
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
        || reference.retention_revision.is_empty()
        || reference.media_type.is_empty()
    {
        return Err(unreadable("invalid or unbounded C4 artifact reference"));
    }
    let blob = store.get(&reference.name, max).map_err(evidence_error)?;
    if blob.bytes.len() as u64 != reference.byte_length
        || sha256_hex(&blob.bytes) != reference.raw_sha256
    {
        return Err(unreadable("C4 artifact raw SHA-256 or length differs"));
    }
    // The ObjectStore port has an ETag, not protected-retention revision
    // attestation. Do not equate the two or claim immutability from this read.
    Ok(blob.bytes)
}

fn canonical<T: Serialize>(value: &T) -> no_readers::Result<Vec<u8>> {
    fn check(value: &serde_json::Value) -> bool {
        match value {
            serde_json::Value::Null | serde_json::Value::Bool(_) => true,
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
    for (ordinal, page) in scan.pages.iter().enumerate() {
        if page.ordinal != ordinal as u64
            || page.status_code != 200
            || &page.request.raw_sha256 != next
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
        read_artifact(store, &page.response, 16 * 1024 * 1024)?;
        match &page.continuation {
            C4Continuation::Terminal if ordinal + 1 == scan.pages.len() => {}
            C4Continuation::Next { request_sha256 }
                if ordinal + 1 < scan.pages.len() && is_hex(request_sha256, 64) =>
            {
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

/// The stage B expects, from trusted context, never from a packet.
pub(in crate::server) enum C4Expected<'a> {
    /// D9's publication: the tenant's WP-B1 seed-origin chain in the
    /// target's coordination store `coordination`.
    SeedPreflight { coordination: &'a dyn ObjectStore },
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

/// `no_readers::Sources` for one suffix-owned transfer (packet B).
pub(in crate::server) struct NoReaderSources<'a> {
    ops: &'a Operations,
    objects: &'a Objects,
    intent: &'a Intent,
    owned: &'a SuffixOwned,
}

impl NoReaderSources<'_> {
    fn reload_inventory(
        &self,
        coordination: &dyn ObjectStore,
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
        let domain = self.ops.no_reader_domain(coordination, self.intent)?;
        let evidence = no_readers::reload(&domain, self, &before, limits)?;
        let receipt = no_readers::persist(coordination, &evidence, limits)?;
        if self.custody()? != before {
            return Err(changed(
                "custody changed while retaining the inventory manifest",
            ));
        }
        Ok(receipt)
    }

    fn live_transfer(&self) -> no_readers::Result<TargetBinding> {
        let current = self
            .ops
            .load(&self.intent.operation_id)
            .map_err(source_error)?;
        if current.intent != *self.intent || self.owned.operation_id() != self.intent.operation_id {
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
        let binding = self
            .ops
            .binding(&self.intent.operation_id)
            .map_err(source_error)?
            .ok_or_else(|| changed("Transfer target binding is missing"))?;
        if tenant_id != &self.intent.tenant_id
            || binding.target != *target
            || binding.tenant != self.intent.tenant_id
            || binding.request_digest != self.intent.request_digest
            || binding.lifecycle_generation != self.owned.lifecycle_generation()
        {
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
        Ok(target.clone())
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

/// Invocation-owned inputs resolved by I, never deserialized from a request.
/// The connected stores and CampaignBinding must come from the trusted resolver.
pub(in crate::server) struct NoReadersCampaign {
    pub sets: Sets,
    pub archive_target_bytes: Vec<u8>,
    pub binding: CampaignBinding,
    pub evidence: Arc<dyn ObjectStore>,
    pub foundation: ArtifactRef,
    pub live: ArtifactRef,
}

struct Authorizer {
    ops: Operations,
    objects: Objects,
    intent: Intent,
    owned: Arc<SuffixOwned>,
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
        let sources = self
            .ops
            .no_reader_sources(&self.objects, &self.intent, &self.owned)
            .map_err(closure_outcome)?;
        let before = sources.custody().map_err(closure_outcome)?;
        let target = sources.live_transfer().map_err(closure_outcome)?;
        let archive: Target = serde_json::from_slice(&self.campaign.archive_target_bytes)
            .map_err(|_| ClosureError::Invalid("archive target JSON"))?;
        archive
            .validate()
            .map_err(|_| ClosureError::Invalid("archive target"))?;
        let store_id =
            crate::server::failover::operations::phase_two::lifecycle::store_id(&archive)
                .map_err(|_| ClosureError::Invalid("archive target store identity"))?;
        let (_, prefix) = self.campaign.sets.coordination();
        if store_id != target.authority_store_id
            || prefix != target.authority_prefix
            || self.campaign.binding.scope.tenant_id != self.intent.tenant_id
            || self.campaign.binding.scope.installation_id != target.installation_id
            || self.campaign.binding.scope.scope_id != target.scope_id
            || self.campaign.binding.scope.lineage != target.lineage
        {
            return Err(ClosureError::Invalid("campaign differs from held Transfer"));
        }
        let closure::Authority::NoReadersAuthorization(expected) = &plan.binding.authority else {
            return Err(ClosureError::Invalid("plan is not seeded ABSENT"));
        };
        let origin = b1::ResolvedSeedOrigin::from_transfer(
            &self.campaign.sets,
            &self.intent.tenant_id,
            &target.installation_id,
            &target.scope_id,
            &target.lineage,
            &self.campaign.archive_target_bytes,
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
                self.campaign.evidence.as_ref(),
                &self.campaign.binding,
                &self.campaign.foundation,
                &self.campaign.live,
                C4Expected::SuffixLive { sources: &sources },
            )
            .map_err(closure_outcome)?;
        if c4.seed_authorization().raw_sha256 != seed.reference().sha256 {
            return Err(ClosureError::Invalid(
                "C4 binds different seed authorization bytes",
            ));
        }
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
        live: &ArtifactRef,
    ) -> no_readers::Result<()> {
        #[derive(Serialize)]
        struct Consumption<'a> {
            schema: &'static str,
            binding_digest: TaggedDigest,
            invocation_id: &'a str,
            live: &'a ArtifactRef,
        }
        if !is_hex(invocation_id, 32) || !is_hex(&live.raw_sha256, 64) {
            return Err(unreadable(
                "invalid C4 invocation identifier or live reference",
            ));
        }
        let binding_digest = tagged("vlite.s8-c4-binding/1", binding)?;
        let name = format!(
            "{}/c4-invocations/{}/{}.json",
            self.prefix, binding_digest.value, invocation_id,
        );
        let bytes = canonical(&Consumption {
            schema: "vlite.s8-c4-consumption/1",
            binding_digest,
            invocation_id,
            live,
        })?;
        // A conflict is never adopted, even with byte-identical contents: an
        // earlier invocation may already have effected its producer call.
        self.store
            .put(&name, &bytes, Cond::Create)
            .map_err(evidence_error)?;
        let found = self.store.get(&name, MAX_BYTES).map_err(evidence_error)?;
        if found.bytes != bytes || found.etag.is_empty() {
            return Err(unreadable("C4 invocation journal has no exact readback"));
        }
        Ok(())
    }

    pub(in crate::server) fn no_readers_authorizer(
        &self,
        objects: Objects,
        intent: Intent,
        owned: Arc<SuffixOwned>,
        campaign: NoReadersCampaign,
    ) -> Arc<dyn NoReadersAuthorizer> {
        Arc::new(Authorizer {
            ops: self.clone(),
            objects,
            intent,
            owned,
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
        };
        sources.live_transfer()?;
        Ok(sources)
    }

    /// B's trusted domain (frozen by item 0): WP-B3's scan domain for the
    /// transfer `intent`. The authority scope comes from its target binding
    /// in `coordination` (the target's connected coordination store), and
    /// the operation root from these operations. The frozen inputs do not
    /// expose the operations store's identity or authenticate `coordination`,
    /// so construction remains Unsupported rather than fabricating a scope.
    pub(in crate::server) fn no_reader_domain<'a>(
        &'a self,
        coordination: &'a dyn ObjectStore,
        intent: &Intent,
    ) -> no_readers::Result<no_readers::Domain<'a>> {
        let _ = coordination;
        let loaded = self.load(&intent.operation_id).map_err(source_error)?;
        if loaded.intent != *intent || !matches!(intent.payload, Payload::Transfer { .. }) {
            return Err(invalid_history(
                "domain requires an authentic retained Transfer",
            ));
        }
        Err(unsupported(
            "Operations has the actual store and root but no trusted store identity/container accessor; no scan domain is invented",
        ))
    }

    /// B's C4 verifier (frozen by item 0; decision 35(e)), on every
    /// producer call. It reads the `foundation` and `live` packets from
    /// the protected `evidence` store and verifies them against `binding`
    /// and the stage B derives from `expected`. Only the outer artifact reads
    /// are implemented; intact artifacts remain Unsupported, never a proof.
    pub(in crate::server) fn verify_campaign_c4(
        &self,
        evidence: &dyn ObjectStore,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        expected: C4Expected<'_>,
    ) -> no_readers::Result<VerifiedCampaignC4> {
        let _ = (binding, expected);
        read_artifact(evidence, foundation, MAX_BYTES)?;
        read_artifact(evidence, live, MAX_BYTES)?;
        Err(unsupported(
            "decision 36 references absent dd009-s8-c4-evidence.md: Finding codes/order, Time and bypass digest preimage are not frozen here",
        ))
    }
}

#[cfg(test)]
#[path = "no_reader_sources_tests.rs"]
mod tests;
