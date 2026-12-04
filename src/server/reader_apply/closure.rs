//! Parent-owned reader reference handoff. Ports must return closed, versioned inventories.
#![cfg_attr(not(test), allow(dead_code))]

use super::enrollment::VerifiedEnrollment;
use crate::server::{authority::HeadRef, cloud_backup as cloud};
use serde::{Deserialize, Serialize};

mod journal;
// DD-009 E7 packet K: the production closure backend.
pub(in crate::server) mod production;
mod replay;
#[allow(unused_imports)] // Adapter-facing API; production wiring is a later slice.
pub(in crate::server) use journal::{ClosureIndex, Entry, Event, Owner};
#[allow(unused_imports)]
pub(in crate::server) use replay::{Resumed, resume};

type Result<T> = std::result::Result<T, ClosureError>;
const MAX_BYTES: usize = 1_048_576;
const SCHEMA: &str = "vlite.reader-reference-closure/1";
const ABSENT_SCHEMA: &str = "vlite.reader-reference-closure/2";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum ClosureError {
    Invalid(&'static str),
    Changed(&'static str),
    Unavailable(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ObjectRef {
    pub name: String,
    pub sha256: String,
    pub etag: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "BindingWire", into = "BindingWire")]
pub(in crate::server) struct Binding {
    pub operation: String,
    pub lifecycle_generation: u64,
    pub epoch: u64,
    pub writer: String,
    pub nonce: String,
    pub binding_generation: u64,
    pub authority: Authority,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Authority {
    ReaderEnrollment(ObjectRef),
    NoReadersAuthorization(ObjectRef),
}

impl Authority {
    fn schema(&self) -> &'static str {
        match self {
            Self::ReaderEnrollment(_) => SCHEMA,
            Self::NoReadersAuthorization(_) => ABSENT_SCHEMA,
        }
    }
}

// Separate strict structs preserve v1 field order without flatten or an optional authority.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum BindingWire {
    Reader(ReaderBindingWire),
    Absent(AbsentBindingWire),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReaderBindingWire {
    operation: String,
    lifecycle_generation: u64,
    epoch: u64,
    writer: String,
    nonce: String,
    binding_generation: u64,
    enrollment: ObjectRef,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AbsentBindingWire {
    operation: String,
    lifecycle_generation: u64,
    epoch: u64,
    writer: String,
    nonce: String,
    binding_generation: u64,
    authority: AbsentAuthorityWire,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
enum AbsentAuthorityWire {
    NoReadersAuthorization(ObjectRef),
}

impl From<BindingWire> for Binding {
    fn from(wire: BindingWire) -> Self {
        match wire {
            BindingWire::Reader(w) => Self {
                operation: w.operation,
                lifecycle_generation: w.lifecycle_generation,
                epoch: w.epoch,
                writer: w.writer,
                nonce: w.nonce,
                binding_generation: w.binding_generation,
                authority: Authority::ReaderEnrollment(w.enrollment),
            },
            BindingWire::Absent(w) => {
                let AbsentAuthorityWire::NoReadersAuthorization(object) = w.authority;
                Self {
                    operation: w.operation,
                    lifecycle_generation: w.lifecycle_generation,
                    epoch: w.epoch,
                    writer: w.writer,
                    nonce: w.nonce,
                    binding_generation: w.binding_generation,
                    authority: Authority::NoReadersAuthorization(object),
                }
            }
        }
    }
}

impl From<Binding> for BindingWire {
    fn from(b: Binding) -> Self {
        match b.authority {
            Authority::ReaderEnrollment(enrollment) => Self::Reader(ReaderBindingWire {
                operation: b.operation,
                lifecycle_generation: b.lifecycle_generation,
                epoch: b.epoch,
                writer: b.writer,
                nonce: b.nonce,
                binding_generation: b.binding_generation,
                enrollment,
            }),
            Authority::NoReadersAuthorization(object) => Self::Absent(AbsentBindingWire {
                operation: b.operation,
                lifecycle_generation: b.lifecycle_generation,
                epoch: b.epoch,
                writer: b.writer,
                nonce: b.nonce,
                binding_generation: b.binding_generation,
                authority: AbsentAuthorityWire::NoReadersAuthorization(object),
            }),
        }
    }
}

pub(in crate::server) struct AuthorizedAbsent {
    pub target_sha256: String,
    pub configuration_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReferenceClosure {
    pub head: HeadRef,
    pub manifest: ObjectRef,
    /// Includes the baseline database/bundles as well as immutable log segments.
    pub segments: Vec<ObjectRef>,
    pub index: Option<ObjectRef>,
}

/// Handle-resolved directory identities, root through leaf, on one volume lifetime.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Root {
    pub volume: String,
    pub ancestors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Reader {
    pub id: String,
    pub slot: Root,
    pub head: HeadRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Work {
    pub id: String,
    pub reader: String,
    pub head: HeadRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Inventory {
    pub revision: String,
    pub configuration_sha256: String,
    pub desired: usize,
    pub old: Vec<Reader>,
    pub successors: Vec<Reader>,
    pub current: Vec<ReferenceClosure>,
    pub replacement: Vec<ReferenceClosure>,
    pub inflight: Vec<Work>,
    pub restores: Vec<String>,
    pub writer_roots: Vec<Root>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Route {
    pub generation: u64,
    pub sha256: String,
    pub readers: Vec<String>,
    pub binding_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Plan {
    pub binding: Binding,
    pub inventory: Inventory,
    pub route: Route,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Serving {
    pub reader: String,
    pub epoch: u64,
    pub writer: String,
    pub nonce: String,
    pub binding_generation: u64,
    pub head: HeadRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct DrainProof {
    pub inventory_revision: String,
    pub settled: Vec<String>,
    pub outstanding: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct HeldReference {
    pub id: String,
    pub reason: String,
    pub closure: ReferenceClosure,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPin {
    object: ObjectRef,
    set_id: String,
    pin: cloud::Pin,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct NoReaderProof {
    configuration_sha256: String,
    inventory_revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) enum ClosureKind {
    Handoff,
    NoReadersRequired(NoReaderProof),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    Prepared,
    Drained,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReaderReferenceClosureReceipt {
    schema: String,
    phase: Phase,
    plan: Plan,
    pins: Vec<RawPin>,
    old_holds: Vec<HeldReference>,
    replacement_holds: Vec<HeldReference>,
    serving: Vec<Serving>,
    drain: DrainProof,
    kind: ClosureKind,
}

/// A digest is not a capability; only `reresolve` constructs this fresh proof.
pub(in crate::server) struct ResolvedClosure {
    digest: String,
    kind: ClosureKind,
    route: Route,
    plan_digest: String,
    prepared_checkpoint: String,
}

impl ResolvedClosure {
    pub(in crate::server) fn digest(&self) -> &str {
        &self.digest
    }

    pub(in crate::server) fn kind(&self) -> &ClosureKind {
        &self.kind
    }

    pub(in crate::server) fn route(&self) -> &Route {
        &self.route
    }

    pub(in crate::server) fn plan_digest(&self) -> &str {
        &self.plan_digest
    }

    pub(in crate::server) fn prepared_checkpoint(&self) -> &str {
        &self.prepared_checkpoint
    }
}

/// S6 A's ledger accepts only Classification, not arbitrary reader records.
/// Implementations must fence all effects to the exact Plan binding and revision.
pub(in crate::server) trait ClosurePort {
    fn plan(&self) -> Result<Plan>;
    fn enrollment(&self, name: &str) -> Result<(Vec<u8>, String)>;
    /// DD-009 32(b) C1: the exact retained seed ABSENT authorization object (bytes, ETag).
    fn no_readers_authorization(&self, _name: &str) -> Result<(Vec<u8>, String)> {
        Err(ClosureError::Unavailable("no-readers authorization"))
    }
    /// DD-009 32(b) C1/C6: decode WP-B1's retained record from exactly these bytes and verify
    /// tenant, lineage, seed, archive target and administrator acceptance against the live
    /// envelope. Production adapters (WP-B4) must never satisfy this from desired == 0 alone.
    fn verify_no_readers_authorization(
        &self,
        _bytes: &[u8],
        _verified: &VerifiedEnrollment,
        _plan: &Plan,
    ) -> Result<AuthorizedAbsent> {
        Err(ClosureError::Unavailable("no-readers authorization"))
    }
    /// Enumerate *all* raw pin names, including undecodable/unreadable objects.
    fn pin_names(&self) -> Result<Vec<String>>;
    fn pin_object(&self, name: &str) -> Result<(Vec<u8>, String)>;
    /// Authenticate manifest bytes, complete segment membership, index and archive head.
    fn closure(&self, head: &HeadRef) -> Result<ReferenceClosure>;
    /// Create-only at the supplied ID; adopt only identical existing content.
    fn hold(&self, id: &str, closure: &ReferenceClosure, reason: &str) -> Result<HeldReference>;
    fn held(&self, id: &str) -> Result<Option<HeldReference>>;
    /// Atomically reject stale owners using the same fence as ClosureIndex.
    /// IDs are never recycled, and a release must compare the exact content.
    fn release(&self, reference: &HeldReference, binding: &Binding, owner: &Owner) -> Result<()>;
    fn serving(&self, reader: &str) -> Result<Serving>;
    fn route(&self) -> Result<Route>;
    /// Positively settle the closed old selection/work roster, not just a local counter.
    fn drain(&self) -> Result<DrainProof>;
    fn read_drain(&self) -> Result<DrainProof>;
    /// Create-only, fenced, exact-bytes readback; retain unknown outcomes.
    fn journal(&self, digest: &str, bytes: &[u8]) -> Result<()>;
    fn read_journal(&self, digest: &str) -> Result<Vec<u8>>;
}

pub(in crate::server) struct ParentHeld {
    receipt: Box<ReaderReferenceClosureReceipt>,
    owner: Owner,
    checkpoint: String,
    superseded: Option<Supersession>,
}

/// The validated Prepared-to-Prepared step (CR-E3-1) that installed a
/// Prepared checkpoint: the checkpoint it superseded, and the owner whose
/// index entry appended it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Supersession {
    predecessor: String,
    owner: Owner,
}

impl Supersession {
    pub(in crate::server) fn predecessor(&self) -> &str {
        &self.predecessor
    }

    pub(in crate::server) fn owner(&self) -> &Owner {
        &self.owner
    }
}

pub(in crate::server) fn begin(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
    owner: &Owner,
) -> Result<ParentHeld> {
    let history = journal::load(port, index, expected, owner)?;
    if history.receipt.is_some() {
        return Err(ClosureError::Changed("closure already started; resume"));
    }
    let plan = port.plan()?;
    if &plan.binding != expected {
        return Err(ClosureError::Changed("lifecycle binding"));
    }
    validate_plan(&plan)?;
    authenticate(port, sets, verified, &plan)?;
    let pins = raw_pins(port, sets)?;
    let kind = kind(&plan.binding, &plan.inventory, &pins)?;
    check_closures(port, &plan.inventory)?;
    let reason = format!("lifecycle:{}", plan.binding.operation);
    // No Drop releases references: errors/unknown outcomes retain all protection.
    let mut old_holds = Vec::new();
    let mut replacement_holds = Vec::new();
    for (role, closures, holds) in [
        ("old", &plan.inventory.current, &mut old_holds),
        (
            "replacement",
            &plan.inventory.replacement,
            &mut replacement_holds,
        ),
    ] {
        for closure in closures {
            journal::check_owner(index, expected, owner)?;
            let id = hold_id(expected, role, closure, &reason)?;
            let held = port.hold(&id, closure, &reason)?;
            if held.id != id || held.reason != reason || &held.closure != closure {
                return Err(ClosureError::Invalid("parent-held reference"));
            }
            require_held(port, &held)?;
            holds.push(held);
        }
    }
    let receipt = ReaderReferenceClosureReceipt {
        schema: plan.binding.authority.schema().into(),
        phase: Phase::Prepared,
        drain: DrainProof {
            inventory_revision: plan.inventory.revision.clone(),
            settled: Vec::new(),
            outstanding: plan
                .inventory
                .inflight
                .iter()
                .map(|w| w.id.clone())
                .collect(),
        },
        plan,
        pins,
        old_holds,
        replacement_holds,
        serving: Vec::new(),
        kind,
    };
    validate_holds(&receipt)?;
    check_sources(port, sets, verified, &receipt)?;
    // A durable prepared checkpoint precedes permission to change routing.
    let checkpoint = journal::checkpoint(port, index, owner, &history.entries, &receipt)?;
    Ok(ParentHeld {
        receipt: Box::new(receipt),
        owner: owner.clone(),
        checkpoint,
        superseded: None,
    })
}

impl ParentHeld {
    pub(in crate::server) fn owner(&self) -> &Owner {
        &self.owner
    }

    pub(in crate::server) fn route(&self) -> &Route {
        &self.receipt.plan.route
    }

    pub(in crate::server) fn checkpoint(&self) -> &str {
        &self.checkpoint
    }

    pub(in crate::server) fn plan_digest(&self) -> Result<String> {
        Ok(cloud::sha_hex(&encode(&self.receipt.plan)?))
    }

    /// The step that installed this checkpoint; `None` for the first one.
    pub(in crate::server) fn superseded(&self) -> Option<&Supersession> {
        self.superseded.as_ref()
    }

    pub(in crate::server) fn supersede(
        mut self,
        port: &impl ClosurePort,
        index: &impl ClosureIndex,
        sets: &cloud::Sets,
        verified: &VerifiedEnrollment,
    ) -> Result<ParentHeld> {
        let history = journal::load(port, index, &self.receipt.plan.binding, &self.owner)?;
        if history.digest.as_deref() != Some(&self.checkpoint)
            || history.receipt.as_ref() != Some(self.receipt.as_ref())
        {
            return Err(ClosureError::Changed("prepared checkpoint"));
        }
        let plan = port.plan()?;
        if plan.binding != self.receipt.plan.binding {
            return Err(ClosureError::Changed("lifecycle binding"));
        }
        validate_plan(&plan)?;
        authenticate(port, sets, verified, &plan)?;
        let superseding = plan.inventory == self.receipt.plan.inventory
            && plan.route.generation > self.receipt.plan.route.generation;
        if !superseding {
            return Err(ClosureError::Changed("superseding plan"));
        }
        let pins = raw_pins(port, sets)?;
        let kind = kind(&plan.binding, &plan.inventory, &pins)?;
        if pins != self.receipt.pins || kind != self.receipt.kind {
            return Err(ClosureError::Changed("superseding plan"));
        }
        for held in self
            .receipt
            .old_holds
            .iter()
            .chain(&self.receipt.replacement_holds)
        {
            require_held(port, held)?;
        }
        self.receipt.plan = plan;
        validate_holds(&self.receipt)?;
        check_sources(port, sets, verified, &self.receipt)?;
        let checkpoint =
            journal::checkpoint(port, index, &self.owner, &history.entries, &self.receipt)?;
        for held in self
            .receipt
            .old_holds
            .iter()
            .chain(&self.receipt.replacement_holds)
        {
            require_held(port, held)?;
        }
        self.superseded = Some(Supersession {
            predecessor: std::mem::replace(&mut self.checkpoint, checkpoint),
            owner: self.owner.clone(),
        });
        Ok(self)
    }

    /// Route publication is allowed only after `begin` returns this owned state.
    pub(in crate::server) fn finish(
        mut self,
        port: &impl ClosurePort,
        index: &impl ClosureIndex,
        sets: &cloud::Sets,
        verified: &VerifiedEnrollment,
    ) -> Result<ResolvedClosure> {
        let history = journal::load(port, index, &self.receipt.plan.binding, &self.owner)?;
        if history.digest.as_deref() != Some(&self.checkpoint)
            || history.receipt.as_ref() != Some(self.receipt.as_ref())
        {
            return Err(ClosureError::Changed("prepared checkpoint"));
        }
        check_sources(port, sets, verified, &self.receipt)?;
        for held in self
            .receipt
            .old_holds
            .iter()
            .chain(&self.receipt.replacement_holds)
        {
            require_held(port, held)?;
        }
        self.receipt.serving = read_serving(port, &self.receipt.plan)?;
        check_route(port, &self.receipt.plan)?;
        self.receipt.drain = port.drain()?;
        check_drain(&self.receipt.plan.inventory, &self.receipt.drain)?;
        check_sources(port, sets, verified, &self.receipt)?;
        check_readback(port, &self.receipt)?;
        // Persist the settled boundary as well; interruption never authorizes early release.
        self.receipt.phase = Phase::Drained;
        journal::checkpoint(port, index, &self.owner, &history.entries, &self.receipt)?;
        replay::finish_drained(
            port,
            index,
            sets,
            verified,
            &self.receipt.plan.binding,
            &self.owner,
        )
    }
}

impl ReaderReferenceClosureReceipt {
    /// Nonterminal decoding never constructs a Closed receipt or capability.
    pub(in crate::server) fn decode_checkpoint(bytes: &[u8]) -> Result<Self> {
        let receipt: Self = decode(bytes)?;
        if receipt.phase == Phase::Closed {
            return Err(ClosureError::Invalid("nonterminal closure phase"));
        }
        receipt.validate()?;
        Ok(receipt)
    }

    pub(in crate::server) fn decode(bytes: &[u8]) -> Result<Self> {
        let receipt: Self = decode(bytes)?;
        if receipt.phase != Phase::Closed {
            return Err(ClosureError::Invalid("closure schema"));
        }
        receipt.validate()?;
        Ok(receipt)
    }

    fn validate(&self) -> Result<()> {
        if self.schema != self.plan.binding.authority.schema() {
            return Err(ClosureError::Invalid("closure schema"));
        }
        validate_plan(&self.plan)?;
        validate_holds(self)?;
        if self.kind != kind(&self.plan.binding, &self.plan.inventory, &self.pins)? {
            return Err(ClosureError::Invalid("closure kind"));
        }
        if self.phase == Phase::Prepared {
            let expected = DrainProof {
                inventory_revision: self.plan.inventory.revision.clone(),
                settled: vec![],
                outstanding: self
                    .plan
                    .inventory
                    .inflight
                    .iter()
                    .map(|w| w.id.clone())
                    .collect(),
            };
            if !self.serving.is_empty() || self.drain != expected {
                return Err(ClosureError::Invalid("prepared proof"));
            }
            return Ok(());
        }
        check_drain(&self.plan.inventory, &self.drain)?;
        if self.serving.len() != self.plan.inventory.successors.len() {
            return Err(ClosureError::Invalid("closure proof"));
        }
        for (reader, serving) in self.plan.inventory.successors.iter().zip(&self.serving) {
            check_serving(&self.plan.binding, reader, serving)?;
        }
        Ok(())
    }
}

pub(in crate::server) fn reresolve(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    expected: &Binding,
    owner: &Owner,
    digest: &str,
) -> Result<ResolvedClosure> {
    let history = journal::load(port, index, expected, owner)?;
    if history.digest.as_deref() != Some(digest)
        || history
            .receipt
            .as_ref()
            .is_none_or(|r| r.phase != Phase::Closed)
    {
        return Err(ClosureError::Changed("unindexed Closed checkpoint"));
    }
    let bytes = port.read_journal(digest)?;
    if cloud::sha_hex(&bytes) != digest {
        return Err(ClosureError::Invalid("closure journal digest"));
    }
    let receipt = ReaderReferenceClosureReceipt::decode(&bytes)?;
    if &receipt.plan.binding != expected {
        return Err(ClosureError::Changed("lifecycle generation"));
    }
    check_sources(port, sets, verified, &receipt)?;
    check_readback(port, &receipt)?;
    for held in &receipt.old_holds {
        if port.held(&held.id)?.is_some() {
            return Err(ClosureError::Changed("old reference still held"));
        }
    }
    for held in &receipt.replacement_holds {
        require_held(port, held)?;
    }
    check_sources(port, sets, verified, &receipt)?;
    journal::check_owner(index, expected, owner)?;
    Ok(ResolvedClosure {
        digest: digest.into(),
        route: receipt.plan.route.clone(),
        plan_digest: cloud::sha_hex(&encode(&receipt.plan)?),
        prepared_checkpoint: history
            .prepared
            .ok_or(ClosureError::Invalid("prepared checkpoint absent"))?,
        kind: receipt.kind,
    })
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(|_| ClosureError::Invalid("record encoding"))?;
    if bytes.len() > MAX_BYTES {
        return Err(ClosureError::Invalid("record size"));
    }
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_BYTES {
        return Err(ClosureError::Invalid("record size"));
    }
    serde_json::from_slice(bytes).map_err(|_| ClosureError::Invalid("record decoding"))
}

fn persist(port: &impl ClosurePort, bytes: &[u8]) -> Result<String> {
    let digest = cloud::sha_hex(bytes);
    let write = port.journal(&digest, bytes);
    if port.read_journal(&digest)? != bytes {
        return Err(write
            .err()
            .unwrap_or(ClosureError::Changed("journal readback")));
    }
    Ok(digest)
}

fn sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_object(object: &ObjectRef) -> bool {
    !object.name.is_empty() && !object.etag.is_empty() && sha(&object.sha256)
}

fn unique<'a>(items: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    items
        .into_iter()
        .all(|item| !item.is_empty() && seen.insert(item))
}

fn valid_head(head: &HeadRef) -> bool {
    head.epoch > 0
        && !head.set_id.is_empty()
        && sha(&head.manifest_sha256)
        && sha(&head.chain_sha256)
        && head.index_sha256.as_deref().is_none_or(sha)
}

fn validate_closure(closure: &ReferenceClosure) -> Result<()> {
    if !valid_head(&closure.head)
        || !valid_object(&closure.manifest)
        || closure.manifest.sha256 != closure.head.manifest_sha256
        || closure.segments.is_empty()
        || closure.segments.iter().any(|o| !valid_object(o))
        || closure.index.as_ref().map(|o| o.sha256.as_str()) != closure.head.index_sha256.as_deref()
        || closure.index.as_ref().is_some_and(|o| !valid_object(o))
        || !unique(
            std::iter::once(closure.manifest.name.as_str())
                .chain(closure.segments.iter().map(|o| o.name.as_str()))
                .chain(closure.index.iter().map(|o| o.name.as_str())),
        )
    {
        return Err(ClosureError::Invalid("incomplete reference closure"));
    }
    Ok(())
}

fn valid_root(root: &Root) -> bool {
    !root.volume.is_empty()
        && !root.ancestors.is_empty()
        && unique(root.ancestors.iter().map(String::as_str))
}

fn overlaps(a: &Root, b: &Root) -> bool {
    a.volume == b.volume
        && (a
            .ancestors
            .last()
            .is_some_and(|id| b.ancestors.contains(id))
            || b.ancestors
                .last()
                .is_some_and(|id| a.ancestors.contains(id)))
}

fn validate_plan(plan: &Plan) -> Result<()> {
    let b = &plan.binding;
    let i = &plan.inventory;
    if b.operation.is_empty()
        || b.lifecycle_generation == 0
        || b.epoch == 0
        || b.writer.is_empty()
        || b.nonce.len() != 32
        || !b
            .nonce
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        || !match &b.authority {
            Authority::ReaderEnrollment(object) => {
                valid_object(object) && object.name.ends_with("/enrollment.json")
            }
            Authority::NoReadersAuthorization(object) => {
                valid_object(object)
                    && object.name.ends_with("/no-readers-authorization.json")
                    && sha(&i.revision)
            }
        }
        || i.revision.is_empty()
        || !sha(&i.configuration_sha256)
        || i.successors.len() != i.desired
        || plan.route.generation == 0
        || !sha(&plan.route.sha256)
        || plan.route.binding_generation != b.binding_generation
        || plan.route.readers
            != i.successors
                .iter()
                .map(|r| r.id.clone())
                .collect::<Vec<_>>()
        || !unique(i.old.iter().chain(&i.successors).map(|r| r.id.as_str()))
        || !unique(i.inflight.iter().map(|w| w.id.as_str()))
        || !unique(i.restores.iter().map(String::as_str))
    {
        return Err(ClosureError::Invalid("closure plan"));
    }
    for closure in i.current.iter().chain(&i.replacement) {
        validate_closure(closure)?;
    }
    for work in &i.inflight {
        if !i.old.iter().any(|reader| reader.id == work.reader)
            || !i.current.iter().any(|closure| closure.head == work.head)
        {
            return Err(ClosureError::Invalid("in-flight selected-head closure"));
        }
    }
    for (readers, closures) in [(&i.old, &i.current), (&i.successors, &i.replacement)] {
        for reader in readers {
            if !valid_root(&reader.slot) || !closures.iter().any(|c| c.head == reader.head) {
                return Err(ClosureError::Invalid("reader selected-head closure"));
            }
            for writer in &i.writer_roots {
                if !valid_root(writer) || overlaps(&reader.slot, writer) {
                    return Err(ClosureError::Invalid("reader slot aliases writer root"));
                }
            }
        }
    }
    Ok(())
}

fn kind(binding: &Binding, i: &Inventory, pins: &[RawPin]) -> Result<ClosureKind> {
    if i.desired != 0 {
        if matches!(binding.authority, Authority::NoReadersAuthorization(_)) {
            return Err(ClosureError::Invalid(
                "no-readers authorization with a reader fleet",
            ));
        }
        return Ok(ClosureKind::Handoff);
    }
    if !i.old.is_empty()
        || !i.successors.is_empty()
        || !i.inflight.is_empty()
        || !i.restores.is_empty()
        || !pins.is_empty()
    {
        return Err(ClosureError::Invalid("no-reader inventory is not empty"));
    }
    Ok(ClosureKind::NoReadersRequired(NoReaderProof {
        configuration_sha256: i.configuration_sha256.clone(),
        inventory_revision: i.revision.clone(),
    }))
}

fn raw_pins(port: &impl ClosurePort, sets: &cloud::Sets) -> Result<Vec<RawPin>> {
    let (_, prefix) = sets.coordination();
    let root = format!("{prefix}reader-pins/");
    let mut names = port.pin_names()?;
    names.sort();
    if !unique(names.iter().map(String::as_str)) {
        return Err(ClosureError::Invalid("raw pin inventory"));
    }
    let mut pins = Vec::new();
    for name in &names {
        let (bytes, etag) = port.pin_object(name)?;
        let pin: cloud::Pin = decode(&bytes)?;
        let (set, file) = name
            .strip_prefix(&root)
            .and_then(|tail| tail.split_once('/'))
            .ok_or(ClosureError::Invalid("raw pin name"))?;
        if set.is_empty()
            || pin.id.is_empty()
            || pin.reason.is_empty()
            || file != format!("{}.json", pin.id)
            || etag.is_empty()
        {
            return Err(ClosureError::Invalid("raw pin identity"));
        }
        pins.push(RawPin {
            object: ObjectRef {
                name: name.clone(),
                sha256: cloud::sha_hex(&bytes),
                etag,
            },
            set_id: set.into(),
            pin,
        });
    }
    let mut after = port.pin_names()?;
    after.sort();
    if after != names {
        return Err(ClosureError::Changed("raw pin roster"));
    }
    Ok(pins)
}

fn authenticate(
    port: &impl ClosurePort,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    plan: &Plan,
) -> Result<()> {
    verified
        .reverify(sets)
        .map_err(|_| ClosureError::Changed("verified enrollment"))?;
    let b = &plan.binding;
    let t = verified.target();
    if b.epoch != t.epoch
        || b.writer != t.writer_id
        || b.nonce != t.startup_attempt_nonce
        || b.binding_generation != t.memory_binding_generation
    {
        return Err(ClosureError::Changed("enrollment claim"));
    }
    match &b.authority {
        Authority::ReaderEnrollment(object) => {
            let (bytes, etag) = port.enrollment(&object.name)?;
            if cloud::sha_hex(&bytes) != object.sha256 || etag != object.etag {
                return Err(ClosureError::Changed("enrollment.json digest or ETag"));
            }
            // K2b flattens EnrollmentBinding, which deliberately has no Deserialize implementation.
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct EnrollmentRecord {
                schema: String,
                operation_id: String,
                epoch: u64,
                writer_id: String,
                claim: ObjectRef,
                first_head: ObjectRef,
                authority_revision: String,
                authority_etag: String,
                target_sha256: String,
            }
            let record: EnrollmentRecord = decode(&bytes)?;
            let authentic = verified.binding();
            let matches_object = |a: &ObjectRef, b: &super::enrollment::ObjectBinding| {
                a.name == b.name && a.sha256 == b.sha256 && a.etag == b.etag
            };
            if record.schema != "vlite.reader-enrollment-binding/1"
                || record.operation_id.is_empty()
                || record.epoch != authentic.epoch
                || record.writer_id != authentic.writer_id
                || !matches_object(&record.claim, &authentic.claim)
                || !matches_object(&record.first_head, &authentic.first_head)
                || record.authority_revision != authentic.authority_revision
                || record.authority_etag != authentic.authority_etag
                || record.target_sha256 != authentic.target_sha256
            {
                return Err(ClosureError::Changed("K2b enrollment record"));
            }
        }
        Authority::NoReadersAuthorization(object) => {
            let (bytes, etag) = port.no_readers_authorization(&object.name)?;
            if cloud::sha_hex(&bytes) != object.sha256 || etag != object.etag {
                return Err(ClosureError::Changed(
                    "no-readers authorization digest or ETag",
                ));
            }
            let authorized = port.verify_no_readers_authorization(&bytes, verified, plan)?;
            if authorized.target_sha256 != verified.binding().target_sha256 {
                return Err(ClosureError::Changed("no-readers authorization target"));
            }
            if authorized.configuration_sha256 != plan.inventory.configuration_sha256 {
                return Err(ClosureError::Changed(
                    "no-readers authorization configuration",
                ));
            }
            if !plan.inventory.current.is_empty() || !plan.inventory.replacement.is_empty() {
                return Err(ClosureError::Invalid("an ABSENT plan names no closure"));
            }
            return Ok(());
        }
    }
    let anchor = &t.selected_head;
    let replacement = &plan.inventory.replacement;
    if !replacement.iter().any(|c| {
        let h = &c.head;
        h.epoch == anchor.epoch
            && h.set_id == anchor.set_id
            && h.sequence == anchor.sequence
            && h.manifest_sha256 == anchor.manifest_sha256
            && h.index_sha256 == anchor.index_sha256
            && h.chain_sha256 == anchor.chain_sha256
    }) {
        return Err(ClosureError::Invalid("missing anchor closure"));
    }
    let observed = sets
        .read_authority()
        .map_err(|_| ClosureError::Unavailable("authority"))?
        .ok_or(ClosureError::Unavailable("authority"))?;
    if let Some(base) = &observed.record.base
        && !plan.inventory.current.iter().any(|c| &c.head == base)
    {
        return Err(ClosureError::Invalid("missing current base closure"));
    }
    if !observed
        .record
        .head
        .as_ref()
        .is_some_and(|h| replacement.iter().any(|c| &c.head == h))
    {
        return Err(ClosureError::Changed("missing current head closure"));
    }
    for reader in &plan.inventory.successors {
        if reader.head.epoch != b.epoch
            || reader.head.sequence < anchor.sequence
            || (reader.head.sequence == anchor.sequence
                && reader.head.chain_sha256 != anchor.chain_sha256)
        {
            return Err(ClosureError::Invalid(
                "successor before anchor or different content",
            ));
        }
    }
    Ok(())
}

fn check_closures(port: &impl ClosurePort, inventory: &Inventory) -> Result<()> {
    for closure in inventory.current.iter().chain(&inventory.replacement) {
        if port.closure(&closure.head)? != *closure {
            return Err(ClosureError::Changed("archive object closure"));
        }
    }
    Ok(())
}

fn check_sources(
    port: &impl ClosurePort,
    sets: &cloud::Sets,
    verified: &VerifiedEnrollment,
    receipt: &ReaderReferenceClosureReceipt,
) -> Result<()> {
    if port.plan()? != receipt.plan {
        return Err(ClosureError::Changed("closed plan"));
    }
    authenticate(port, sets, verified, &receipt.plan)?;
    if raw_pins(port, sets)? != receipt.pins {
        return Err(ClosureError::Changed("raw pins"));
    }
    for pin in &receipt.pins {
        if !receipt
            .plan
            .inventory
            .current
            .iter()
            .any(|c| c.head.set_id == pin.set_id)
        {
            return Err(ClosureError::Invalid("pin without current closure"));
        }
    }
    check_closures(port, &receipt.plan.inventory)?;
    if port.plan()? != receipt.plan {
        return Err(ClosureError::Changed("inventory during read"));
    }
    Ok(())
}

fn validate_holds(receipt: &ReaderReferenceClosureReceipt) -> Result<()> {
    if !unique(
        receipt
            .old_holds
            .iter()
            .chain(&receipt.replacement_holds)
            .map(|h| h.id.as_str()),
    ) {
        return Err(ClosureError::Invalid("aliased reference handles"));
    }
    let reason = format!("lifecycle:{}", receipt.plan.binding.operation);
    for (role, closures, holds) in [
        ("old", &receipt.plan.inventory.current, &receipt.old_holds),
        (
            "replacement",
            &receipt.plan.inventory.replacement,
            &receipt.replacement_holds,
        ),
    ] {
        if holds.len() != closures.len()
            || closures.iter().zip(holds).any(|(c, h)| {
                &h.closure != c
                    || h.reason != reason
                    || hold_id(&receipt.plan.binding, role, c, &reason).as_ref() != Ok(&h.id)
            })
        {
            return Err(ClosureError::Invalid("incomplete parent-held closure"));
        }
    }
    Ok(())
}

fn hold_id(
    binding: &Binding,
    role: &str,
    closure: &ReferenceClosure,
    reason: &str,
) -> Result<String> {
    Ok(cloud::sha_hex(&encode(&(
        "vlite.reader-reference-hold/1",
        binding,
        role,
        closure,
        reason,
    ))?))
}

fn require_held(port: &impl ClosurePort, held: &HeldReference) -> Result<()> {
    if port.held(&held.id)?.as_ref() != Some(held) {
        return Err(ClosureError::Changed("parent-held pin"));
    }
    Ok(())
}

fn check_serving(binding: &Binding, reader: &Reader, serving: &Serving) -> Result<()> {
    if serving.reader != reader.id
        || serving.epoch != binding.epoch
        || serving.writer != binding.writer
        || serving.nonce != binding.nonce
        || serving.binding_generation != binding.binding_generation
        || serving.head != reader.head
    {
        return Err(ClosureError::Changed("successor readback"));
    }
    Ok(())
}

fn read_serving(port: &impl ClosurePort, plan: &Plan) -> Result<Vec<Serving>> {
    plan.inventory
        .successors
        .iter()
        .map(|reader| {
            let serving = port.serving(&reader.id)?;
            check_serving(&plan.binding, reader, &serving)?;
            Ok(serving)
        })
        .collect()
}

fn check_route(port: &impl ClosurePort, plan: &Plan) -> Result<()> {
    if port.route()? != plan.route {
        return Err(ClosureError::Changed("route generation or content"));
    }
    Ok(())
}

fn check_drain(inventory: &Inventory, drain: &DrainProof) -> Result<()> {
    if drain.inventory_revision != inventory.revision
        || !drain.outstanding.is_empty()
        || drain.settled
            != inventory
                .inflight
                .iter()
                .map(|w| w.id.clone())
                .collect::<Vec<_>>()
    {
        return Err(ClosureError::Changed("old work not positively drained"));
    }
    Ok(())
}

fn check_readback(port: &impl ClosurePort, receipt: &ReaderReferenceClosureReceipt) -> Result<()> {
    if read_serving(port, &receipt.plan)? != receipt.serving || port.read_drain()? != receipt.drain
    {
        return Err(ClosureError::Changed("reader or drain proof"));
    }
    check_drain(&receipt.plan.inventory, &receipt.drain)?;
    check_route(port, &receipt.plan)
}

#[cfg(test)]
#[path = "closure_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "closure/authority_tests.rs"]
mod authority_tests;

#[cfg(test)]
#[path = "closure/supersede_tests.rs"]
mod supersede_tests;
