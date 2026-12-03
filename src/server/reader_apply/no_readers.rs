//! Standalone DD-009 decision 32(b) restricted seeded-ABSENT evidence.
// No production composition exists until the provenance accessors and C1/C4
// qualification are supplied. These values are not K3 authority or drain proofs.
#![allow(dead_code)]

use std::collections::BTreeSet;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::server::{
    cloud_backup::{Cond, ObjectStore, StoreError},
    control_state::{Kind, ReadRouting, Receipt, Route, route_digest},
    failover::operations::phase_two::lifecycle::suffix::contract::SuffixIdentity,
};

pub(in crate::server) type Result<T> = std::result::Result<T, Outcome>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Code {
    Listing,
    Capacity,
    RawPins,
    Materializations,
    Binding,
    CreateIntent,
    InvalidHistory,
    RouteGenesis,
    RouteChain,
    Owner,
    Store,
    ManifestConflict,
    ManifestReadback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum Category {
    Changed,
    Unreadable,
    Persistence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Outcome {
    Refused { code: Code, reason: String },
    Pending { category: Category, reason: String },
    Unsupported { reason: String },
}

fn refused(code: Code, reason: &str) -> Outcome {
    Outcome::Refused {
        code,
        reason: reason.into(),
    }
}

fn pending(category: Category, reason: &str) -> Outcome {
    Outcome::Pending {
        category,
        reason: reason.into(),
    }
}

fn store_error(error: StoreError) -> Outcome {
    match error {
        StoreError::NotFound | StoreError::Conflict => {
            pending(Category::Changed, "a listed or source object changed")
        }
        StoreError::Unknown(_) => pending(Category::Unreadable, "store outcome is unknown"),
        StoreError::Failed(_) => {
            refused(Code::Store, "store refused access or returned invalid data")
        }
        StoreError::TooLarge => refused(Code::Capacity, "object byte budget exceeded"),
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct Scope {
    /// Canonical account/endpoint identity from the trusted store resolver.
    pub store_id: String,
    pub container: String,
    pub prefix: String,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::server) struct Limits {
    pub page_size: usize,
    pub pages: usize,
    pub objects: usize,
    /// Names, markers and (for operation history) fetched bytes.
    pub bytes: u64,
    pub object_bytes: u64,
    pub manifest_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct Scan {
    scope: Scope,
    names: Vec<String>,
    pages: usize,
    bytes: u64,
    transcript_digest: String,
    terminal: bool,
}

fn charge(total: &mut u64, size: usize, max: u64) -> Result<()> {
    *total = total
        .checked_add(
            u64::try_from(size).map_err(|_| refused(Code::Capacity, "byte count overflow"))?,
        )
        .filter(|value| *value <= max)
        .ok_or_else(|| refused(Code::Capacity, "byte budget exceeded"))?;
    Ok(())
}

fn frame(hash: &mut Sha256, value: &[u8]) {
    hash.update((value.len() as u64).to_be_bytes());
    hash.update(value);
}

fn marker_frame(hash: &mut Sha256, marker: Option<&str>) {
    hash.update([u8::from(marker.is_some())]);
    if let Some(marker) = marker {
        frame(hash, marker.as_bytes());
    }
}

/// Traverses one fixed native listing to an explicit terminal marker. A
/// transcript proves traversal, not snapshot isolation or producer exclusion.
pub(in crate::server) fn strict_scan(
    store: &dyn ObjectStore,
    scope: Scope,
    limits: Limits,
) -> Result<Scan> {
    if !(1..=5000).contains(&limits.page_size)
        || limits.pages == 0
        || scope.store_id.is_empty()
        || scope.container.is_empty()
        || scope.prefix.is_empty()
    {
        return Err(refused(
            Code::Listing,
            "invalid fixed listing scope or limits",
        ));
    }
    let mut scan = Scan {
        scope,
        names: Vec::new(),
        pages: 0,
        bytes: 0,
        transcript_digest: String::new(),
        terminal: false,
    };
    let mut hash = Sha256::new();
    frame(&mut hash, b"vlite.no-reader-listing/1");
    let mut marker: Option<String> = None;
    let mut seen_markers = BTreeSet::new();
    loop {
        if scan.pages >= limits.pages {
            return Err(refused(Code::Capacity, "page budget exceeded"));
        }
        let page = store
            .list_page(&scan.scope.prefix, marker.as_deref(), limits.page_size)
            .map_err(store_error)?;
        scan.pages += 1;
        if page.names.len() > limits.page_size
            || scan
                .names
                .len()
                .checked_add(page.names.len())
                .is_none_or(|count| count > limits.objects)
        {
            return Err(refused(
                Code::Capacity,
                "object or page-size budget exceeded",
            ));
        }
        hash.update(b"page");
        marker_frame(&mut hash, marker.as_deref());
        hash.update((page.names.len() as u64).to_be_bytes());
        for name in page.names {
            if !name.starts_with(&scan.scope.prefix)
                || scan.names.last().is_some_and(|last| last >= &name)
            {
                return Err(refused(
                    Code::Listing,
                    "foreign, unordered or duplicate name",
                ));
            }
            charge(&mut scan.bytes, name.len(), limits.bytes)?;
            frame(&mut hash, name.as_bytes());
            scan.names.push(name);
        }
        marker_frame(&mut hash, page.next_marker.as_deref());
        match page.next_marker {
            None => {
                scan.terminal = true;
                scan.transcript_digest = format!("{:x}", hash.finalize());
                return Ok(scan);
            }
            Some(next) => {
                charge(&mut scan.bytes, next.len(), limits.bytes)?;
                if next.is_empty() || !seen_markers.insert(next.clone()) {
                    return Err(refused(
                        Code::Listing,
                        "empty or repeated continuation marker",
                    ));
                }
                marker = Some(next);
            }
        }
    }
}

fn empty_scan(store: &dyn ObjectStore, scope: Scope, limits: Limits, code: Code) -> Result<Scan> {
    let scan = strict_scan(store, scope, limits)?;
    if !scan.names.is_empty() {
        return Err(refused(
            code,
            "the restricted empty domain contains an object",
        ));
    }
    Ok(scan)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct Reference {
    pub name: String,
    pub digest: String,
    pub etag: String,
}

impl Reference {
    fn valid(&self) -> bool {
        !self.name.is_empty()
            && !self.etag.is_empty()
            && self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct Owner {
    pub attempt: String,
    pub fence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct Custody {
    pub identity: SuffixIdentity,
    pub transfer: bool,
    pub cancellation_requested: bool,
    pub slot: Reference,
    pub owner: Option<Owner>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct RouteLink {
    pub previous: Option<String>,
    pub route: Route,
    pub generation: u64,
    pub operation: String,
    pub request_digest: String,
    pub receipt: Reference,
    pub slot_receipt: Receipt,
}

/// Only an authenticated complete publication history may supply this input.
/// A current Snapshot plus its latest lifecycle receipt cannot construct it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct RouteHistory {
    pub tenant: String,
    pub expected_route_at_reservation: Option<String>,
    pub record_at_reservation: Option<String>,
    pub permanent_writer_profile: bool,
    pub reservation: Reference,
    pub current: Option<String>,
    pub links: Vec<RouteLink>,
    pub observation: Reference,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct OperationObject {
    pub tenant: String,
    pub create: bool,
    pub intent: Reference,
}

/// Trusted live readers, not caller-supplied serialized proof capabilities.
/// There is deliberately no production implementation in WP-B3. Missing
/// accessors always return Unsupported, including when a scan is empty.
pub(in crate::server) trait Sources {
    fn custody(&self) -> Result<Custody> {
        Err(Outcome::Unsupported {
            reason: "live exact Transfer target/slot and suffix-fence accessor required".into(),
        })
    }

    fn route_history(&self) -> Result<RouteHistory> {
        Err(Outcome::Unsupported {
            reason: "authenticated unrouted reservation and complete E4 history required".into(),
        })
    }

    /// Authenticate every raw operation object, resolving its retained intent
    /// through Operations::load. Unknown ancillary records must not be skipped.
    fn operation_object(&self, _name: &str, _bytes: &[u8]) -> Result<OperationObject> {
        Err(Outcome::Unsupported {
            reason: "Operations raw-object classification and authentic intent accessor required"
                .into(),
        })
    }
}

fn prove_routes(history: RouteHistory) -> Result<RouteHistory> {
    if history.expected_route_at_reservation.is_some()
        || history.record_at_reservation.is_some()
        || !history.permanent_writer_profile
        || !history.reservation.valid()
        || !history.observation.valid()
    {
        return Err(refused(
            Code::RouteGenesis,
            "no authenticated unrouted managed genesis",
        ));
    }
    let mut previous = None;
    let mut generation = 0;
    let mut receipts = BTreeSet::new();
    for link in &history.links {
        let route = &link.route;
        let route_hash = route_digest(route);
        if link.previous != previous
            || route.tenant != history.tenant
            || route.kind != Kind::Dedicated
            || route.authority_mode.is_some()
            || route.epoch.is_none_or(|epoch| epoch == 0)
            || route.read_routing != ReadRouting::WriterOnly
            || route.reader.is_some()
            || link.generation <= generation
            || link.slot_receipt.generation != link.generation
            || link.slot_receipt.route_digest != route_hash
            || link.slot_receipt.operation_id != link.operation
            || link.slot_receipt.request_digest != link.request_digest
            || link.slot_receipt.lineage != route.lineage
            || Some(link.slot_receipt.epoch) != route.epoch
            || link.slot_receipt.proof_digest.is_empty()
            || link.operation.is_empty()
            || link.request_digest.is_empty()
            || !link.receipt.valid()
            || !receipts.insert(link.receipt.name.clone())
        {
            return Err(refused(
                Code::RouteChain,
                "incomplete or non-writer E4 receipt chain",
            ));
        }
        previous = Some(route_hash);
        generation = link.generation;
    }
    if history.current != previous {
        return Err(refused(
            Code::RouteChain,
            "current route lacks its complete E4 chain",
        ));
    }
    Ok(history)
}

pub(in crate::server) struct Domain<'a> {
    pub coordination: &'a dyn ObjectStore,
    pub operations: &'a dyn ObjectStore,
    /// A ends in '/', O does not. Both come from trusted resolvers.
    pub authority: Scope,
    pub operation_root: Scope,
}

fn child(scope: &Scope, suffix: &str) -> Scope {
    Scope {
        prefix: format!("{}{suffix}", scope.prefix),
        ..scope.clone()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct OperationReference {
    object: Reference,
    intent: OperationObject,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(in crate::server) struct InventoryEvidence {
    authority: Scope,
    operation_root: Scope,
    custody: Custody,
    scans: Vec<Scan>,
    operations: Vec<OperationReference>,
    routes: RouteHistory,
}

fn check_custody(actual: &Custody, expected: &Custody) -> Result<()> {
    if actual
        .owner
        .as_ref()
        .is_some_and(|owner| owner.attempt != expected.identity.attempt)
    {
        return Err(refused(
            Code::Owner,
            "a different suffix owner holds custody",
        ));
    }
    if actual != expected
        || !actual.transfer
        || actual.cancellation_requested
        || !actual.slot.valid()
        || actual.owner.as_ref()
            != Some(&Owner {
                attempt: expected.identity.attempt.clone(),
                fence: expected.identity.fence,
            })
    {
        return Err(pending(
            Category::Changed,
            "Transfer slot, target or owner fence changed",
        ));
    }
    Ok(())
}

/// Fresh custody reads bracket all structural scans and route provenance.
/// Success here is inventory evidence only: C1, C4, K1 and the suffix's
/// protections/positive drain remain independent mandatory gates.
pub(in crate::server) fn reload(
    domain: &Domain<'_>,
    sources: &impl Sources,
    expected: &Custody,
    limits: Limits,
) -> Result<InventoryEvidence> {
    let tenant = &expected.identity.tenant;
    if !expected.identity.valid()
        || tenant.len() != 32
        || !tenant
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || !domain.authority.prefix.ends_with('/')
        || domain.operation_root.prefix.is_empty()
        || domain.operation_root.prefix.ends_with('/')
        || domain.authority.store_id != expected.identity.authority_store_id
        || domain.authority.prefix != expected.identity.authority_prefix
    {
        return Err(refused(
            Code::InvalidHistory,
            "invalid or foreign trusted domain",
        ));
    }
    let before = sources.custody()?;
    check_custody(&before, expected)?;
    let pins = empty_scan(
        domain.coordination,
        child(&domain.authority, "reader-pins/"),
        limits,
        Code::RawPins,
    )?;
    let materializations = empty_scan(
        domain.operations,
        child(
            &domain.operation_root,
            &format!("/reader-materializations/{tenant}/"),
        ),
        limits,
        Code::Materializations,
    )?;
    let bindings = empty_scan(
        domain.operations,
        child(
            &domain.operation_root,
            &format!("/archive-targets/{tenant}/"),
        ),
        limits,
        Code::Binding,
    )?;
    let mut operations = strict_scan(
        domain.operations,
        child(&domain.operation_root, "/operations/"),
        limits,
    )?;
    let mut references = Vec::new();
    for name in &operations.names {
        let blob = domain
            .operations
            .get(name, limits.object_bytes)
            .map_err(store_error)?;
        charge(&mut operations.bytes, blob.bytes.len(), limits.bytes)?;
        let intent = sources.operation_object(name, &blob.bytes)?;
        let object = Reference {
            name: name.clone(),
            digest: digest(&blob.bytes),
            etag: blob.etag,
        };
        if !intent.intent.valid() || !object.valid() || intent.tenant.is_empty() {
            return Err(refused(
                Code::InvalidHistory,
                "invalid retained operation reference",
            ));
        }
        if intent.tenant == *tenant && intent.create {
            return Err(refused(
                Code::CreateIntent,
                "a retained Create may bind this tenant",
            ));
        }
        references.push(OperationReference { object, intent });
    }
    let routes = prove_routes(sources.route_history()?)?;
    if routes.tenant != *tenant {
        return Err(refused(
            Code::RouteGenesis,
            "route provenance belongs to another tenant",
        ));
    }
    let after = sources.custody()?;
    check_custody(&after, expected)?;
    check_custody(&after, &before)?;
    Ok(InventoryEvidence {
        authority: domain.authority.clone(),
        operation_root: domain.operation_root.clone(),
        custody: after,
        scans: vec![pins, materializations, bindings, operations],
        operations: references,
        routes,
    })
}

#[derive(Serialize)]
struct EmptyMemberships {
    readers: [String; 0],
    successors: [String; 0],
    inflight: [String; 0],
    restores: [String; 0],
    raw_pins: [String; 0],
}

#[derive(Serialize)]
struct Manifest<'a> {
    schema: &'static str,
    authority: &'a Scope,
    operation_root: &'a Scope,
    custody: &'a Custody,
    scans: &'a [Scan],
    operations: &'a [OperationReference],
    routes: &'a RouteHistory,
    empty_memberships: EmptyMemberships,
}

/// Canonical v1 encoding: fixed struct field order, compact serde JSON,
/// ordered scan/route transcripts, no maps, no optional-field elision.
fn canonical_manifest(evidence: &InventoryEvidence) -> Result<Vec<u8>> {
    serde_json::to_vec(&Manifest {
        schema: "vlite.no-reader-inventory/1",
        authority: &evidence.authority,
        operation_root: &evidence.operation_root,
        custody: &evidence.custody,
        scans: &evidence.scans,
        operations: &evidence.operations,
        routes: &evidence.routes,
        empty_memberships: EmptyMemberships {
            readers: [],
            successors: [],
            inflight: [],
            restores: [],
            raw_pins: [],
        },
    })
    .map_err(|_| {
        refused(
            Code::InvalidHistory,
            "manifest cannot be canonically encoded",
        )
    })
}

fn manifest_name(evidence: &InventoryEvidence, revision: &str) -> String {
    let mut hash = Sha256::new();
    for field in [
        &evidence.authority.store_id,
        &evidence.authority.container,
        &evidence.authority.prefix,
        &evidence.custody.identity.tenant,
        &evidence.custody.identity.target_digest,
    ] {
        frame(&mut hash, field.as_bytes());
    }
    let domain = format!("{:x}", hash.finalize());
    format!(
        "{}reader-closure/v1/{domain}/inventories/{revision}.json",
        evidence.authority.prefix
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct PersistedInventory {
    pub revision: String,
    pub reference: Reference,
}

/// `coordination` must be the same trusted store used by `reload`. This
/// immutable write grants no custody and never authorizes K3 advancement.
pub(in crate::server) fn persist(
    coordination: &dyn ObjectStore,
    evidence: &InventoryEvidence,
    limits: Limits,
) -> Result<PersistedInventory> {
    let bytes = canonical_manifest(evidence)?;
    if bytes.len() as u64 > limits.manifest_bytes {
        return Err(refused(Code::Capacity, "manifest byte budget exceeded"));
    }
    let revision = digest(&bytes);
    let name = manifest_name(evidence, &revision);
    let adopted = match coordination.put(&name, &bytes, Cond::Create) {
        Ok(_) => false,
        Err(StoreError::Conflict) => true,
        Err(StoreError::Unknown(_)) => true,
        Err(error) => return Err(store_error(error)),
    };
    let readback = coordination
        .get(&name, limits.manifest_bytes)
        .map_err(|error| match error {
            StoreError::NotFound | StoreError::Unknown(_) => pending(
                Category::Persistence,
                "manifest write has no exact readback",
            ),
            error => store_error(error),
        })?;
    if readback.bytes != bytes {
        return Err(refused(
            if adopted {
                Code::ManifestConflict
            } else {
                Code::ManifestReadback
            },
            "immutable manifest bytes differ",
        ));
    }
    if readback.etag.is_empty() {
        return Err(refused(
            Code::ManifestReadback,
            "manifest has no actual ETag",
        ));
    }
    Ok(PersistedInventory {
        reference: Reference {
            name,
            digest: revision.clone(),
            etag: readback.etag,
        },
        revision,
    })
}

#[cfg(test)]
#[path = "no_readers_tests.rs"]
mod tests;
