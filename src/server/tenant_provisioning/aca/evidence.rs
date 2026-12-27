//! DD-005 offline collectors. These ports are trust boundaries, not live adapters.
//!
//! Implementations must authenticate their independent read authority, bind the
//! nonce to the actual read (not relabel a cache), and attest a complete effective
//! access/inventory and a remaining read lease. A lease must come from that
//! authority, never a locally invented timestamp or clock qualification. Desired
//! bodies, role names, templates and tenant/replica self-reports cannot implement
//! these contracts. The managed identity transport can inspect ARM, but has
//! no attested lease. No live provider can authorize publication (OD-002).
//!
//! Local monotonic lease aging only narrows validity; it does not qualify OD-005
//! or cover a pause between the final check and a remote publication commit.
//! Collected scopes do not authorize `recover_pins`: its opaque `Sets` argument
//! cannot authenticate an account/container/prefix binding in this slice.
#![allow(dead_code)]

use super::*;
use crate::server::tenant_provisioning::archive_target;
use crate::server::tenant_provisioning::reader_inputs::{self, Archive, Identity};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

/// Expected identity/scope comes from already resolved accepted inputs and the
/// store's lifecycle route. None of these declarations is evidence by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct Binding {
    tenant: String,
    operation: String,
    request_digest: String,
    attempt: String,
    /// The fence generation `attempt` holds once it claims from the journal
    /// read when the binding was built ([`Journal::claim_epoch`]). Evidence
    /// is that claim's alone: after another owner takes over and `attempt`
    /// takes back, the attempt name matches but this generation does not.
    fence: u64,
    create_operation: String,
    create_request_digest: String,
    target_generation: u64,
    archive: Archive,
    control_object: String,
    identity: Identity,
    app: String,
    endpoint: String,
    config_digest: String,
    delivery_generation: u64,
    staleness_bound_ms: u64,
    lineage: u64,
    binding_generation: u64,
    epoch: Option<u64>,
}

impl Binding {
    pub(in crate::server::tenant_provisioning) fn archive(&self) -> &Archive {
        &self.archive
    }

    pub(in crate::server::tenant_provisioning) fn identity(&self) -> &Identity {
        &self.identity
    }

    pub(in crate::server::tenant_provisioning) fn app(&self) -> &str {
        &self.app
    }

    pub(in crate::server::tenant_provisioning) fn tenant(&self) -> &str {
        &self.tenant
    }

    pub(in crate::server::tenant_provisioning) fn target_generation(&self) -> u64 {
        self.target_generation
    }

    /// Only the store chooses the create, its generation and both archive targets.
    pub(in crate::server::tenant_provisioning) fn for_reader(
        ops: &Operations,
        objects: &Objects,
        intent: &Intent,
        attempt: &str,
        coordination: Option<&crate::server::cloud_backup::Sets>,
    ) -> Result<Self, ApiError> {
        Ok(Self::resolve_reader(ops, objects, intent, attempt, coordination)?.0)
    }

    fn resolve_reader(
        ops: &Operations,
        objects: &Objects,
        intent: &Intent,
        attempt: &str,
        coordination: Option<&crate::server::cloud_backup::Sets>,
    ) -> Result<
        (
            Self,
            reader_inputs::Resolved,
            Option<crate::server::reader_apply::enrollment::VerifiedEnrollment>,
        ),
        ApiError,
    > {
        let loaded = ops.load(&intent.operation_id)?;
        if loaded.intent != *intent {
            return Err(unproven());
        }
        let stored = archive_target::for_reader(ops, intent)?;
        let fence = Fence {
            attempt: attempt.to_owned(),
            epoch: ops.journal(&intent.operation_id)?.claim_epoch(attempt),
        };
        let (snapshot, _) = objects.read()?;
        let (resolved, verified) = reader_inputs::dispatch_change(
            ops,
            reader_inputs::classify(&snapshot, &intent.tenant_id),
            &loaded,
            &stored,
            coordination,
            snapshot
                .record_for(&intent.tenant_id)
                .map(|route| route.binding_generation),
        )?;
        let binding = Self::from_snapshot(&snapshot, intent, &fence, &stored, &resolved)?;
        Ok((binding, resolved, verified))
    }

    fn from_resolved(
        objects: &Objects,
        intent: &Intent,
        fence: &Fence,
        stored: &archive_target::Reader,
        resolved: &reader_inputs::Resolved,
    ) -> Result<Self, ApiError> {
        let (snapshot, _) = objects.read()?;
        Self::from_snapshot(&snapshot, intent, fence, stored, resolved)
    }

    fn from_snapshot(
        snapshot: &Snapshot,
        intent: &Intent,
        fence: &Fence,
        stored: &archive_target::Reader,
        resolved: &reader_inputs::Resolved,
    ) -> Result<Self, ApiError> {
        let archive = &stored.archive;
        let route = snapshot
            .record_for(&intent.tenant_id)
            .ok_or_else(state_invalid)?;
        let Payload::SetReaders {
            tenant_id,
            fleet:
                Fleet::Present {
                    reader_profile,
                    scaling_rule,
                    ..
                },
        } = &intent.payload
        else {
            return Err(unproven());
        };
        if fence.attempt.is_empty()
            || fence.epoch == 0
            || tenant_id != &intent.tenant_id
            || resolved.tenant_id != intent.tenant_id
            || archive.tenant_id != intent.tenant_id
            || reader_profile != &resolved.reader_profile
            || scaling_rule != &resolved.scaling_rule
            || !resolved.identity.valid()
            || archive.control_projection.is_none()
        {
            return Err(unproven());
        }
        Ok(Self {
            tenant: intent.tenant_id.clone(),
            operation: intent.operation_id.clone(),
            request_digest: intent.request_digest.clone(),
            attempt: fence.attempt.clone(),
            fence: fence.epoch,
            create_operation: stored.create_operation.clone(),
            create_request_digest: stored.create_request_digest.clone(),
            target_generation: stored.target_generation,
            archive: archive.clone(),
            control_object: resolved.control_object.clone(),
            identity: resolved.identity.clone(),
            app: resolved.reader.resource.clone(),
            endpoint: resolved.endpoint.clone(),
            config_digest: resolved.reader.config_digest.clone(),
            delivery_generation: resolved.delivery.generation,
            staleness_bound_ms: resolved.staleness_bound_ms,
            lineage: route.lineage,
            binding_generation: route.binding_generation,
            epoch: route.epoch,
        })
    }

    fn check(&self, intent: &Intent, fence: &Fence) -> Result<(), ApiError> {
        if self.tenant != intent.tenant_id
            || self.operation != intent.operation_id
            || self.request_digest != intent.request_digest
            || self.attempt != fence.attempt
            || self.fence != fence.epoch
        {
            return Err(unproven());
        }
        Ok(())
    }

    fn route(&self, route: &Route) -> Result<(), ApiError> {
        if self.lineage != route.lineage
            || self.binding_generation != route.binding_generation
            || self.epoch != route.epoch
        {
            return Err(unproven());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct Request {
    pub(in crate::server::tenant_provisioning) binding: Binding,
    nonce: [u8; 32],
}

impl Request {
    pub(in crate::server::tenant_provisioning) fn nonce(&self) -> &[u8; 32] {
        &self.nonce
    }

    pub(in crate::server::tenant_provisioning) fn new(binding: &Binding) -> Result<Self, ApiError> {
        let mut nonce = [0; 32];
        getrandom::fill(&mut nonce).map_err(|_| unavailable())?;
        Ok(Self {
            binding: binding.clone(),
            nonce,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) enum Completeness {
    Complete,
    Partial,
    Ambiguous,
}

/// A typed authenticated read receipt. Providers must refuse authentication
/// failures, unavailable reads and unproven freshness rather than filling fields.
pub(in crate::server::tenant_provisioning) struct Read<T> {
    pub(in crate::server::tenant_provisioning) request: Request,
    pub(in crate::server::tenant_provisioning) completeness: Completeness,
    pub(in crate::server::tenant_provisioning) version: String,
    pub(in crate::server::tenant_provisioning) remaining_lease: Duration,
    pub(in crate::server::tenant_provisioning) value: T,
}

impl<T> Read<T> {
    fn check(&self, request: &Request, started: Duration) -> Result<Lease, ApiError> {
        if self.request != *request
            || self.completeness != Completeness::Complete
            || self.version.trim().is_empty()
        {
            return Err(unproven());
        }
        let lease = Lease {
            started,
            duration: self.remaining_lease,
        };
        lease.check()?;
        Ok(lease)
    }
}

struct Lease {
    started: Duration,
    duration: Duration,
}

impl Lease {
    fn check(&self) -> Result<(), ApiError> {
        if monotonic()
            .and_then(|now| now.checked_sub(self.started))
            .is_none_or(|age| age >= self.duration)
        {
            return Err(unproven());
        }
        Ok(())
    }
}

/// Authenticated resource/client-to-object-ID mapping, not a desired identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct Subject {
    pub(in crate::server::tenant_provisioning) identity: Identity,
    pub(in crate::server::tenant_provisioning) directory_tenant: String,
    pub(in crate::server::tenant_provisioning) principal: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server::tenant_provisioning) enum Access {
    Read,
    /// One exact blob path, not a prefix or a container listing.
    ReadObject,
    List,
    Write,
    Add,
    Delete,
    /// Includes unknown actions, control-plane elevation, delegation, keys,
    /// shared/writer mounts and any capability not representable below.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server::tenant_provisioning) struct Permission {
    pub(in crate::server::tenant_provisioning) account: String,
    pub(in crate::server::tenant_provisioning) container: String,
    /// ReadObject requires equality. Other rights require a starts-with
    /// condition on the blob path, or on the request prefix for List.
    pub(in crate::server::tenant_provisioning) path: String,
    pub(in crate::server::tenant_provisioning) access: Access,
}

pub(in crate::server::tenant_provisioning) struct EffectiveAccess {
    pub(in crate::server::tenant_provisioning) target_generation: u64,
    pub(in crate::server::tenant_provisioning) subject: Subject,
    /// Closed-world, normalized effective rights across all inherited/direct
    /// grants, conditions, denies and credential/mount escape paths. An unknown
    /// right must be Other, not omitted. Role names are not effective rights.
    pub(in crate::server::tenant_provisioning) permissions: Vec<Permission>,
}

// A caller cannot turn its own desired state into an authenticated read by
// implementing a port. Only the test recordings implement this seal today.
mod sealed {
    pub trait Source {}
}

pub(in crate::server::tenant_provisioning) trait EffectivePermissionSource:
    sealed::Source
{
    fn read_effective(&self, request: &Request) -> Result<Read<EffectiveAccess>, ApiError>;
}

/// Complete platform inventory, including inactive revisions and every replica.
pub(in crate::server::tenant_provisioning) struct PlatformFleet {
    pub(in crate::server::tenant_provisioning) target_generation: u64,
    pub(in crate::server::tenant_provisioning) subject: Subject,
    pub(in crate::server::tenant_provisioning) app: String,
    pub(in crate::server::tenant_provisioning) config_digest: String,
    pub(in crate::server::tenant_provisioning) delivery_generation: u64,
    pub(in crate::server::tenant_provisioning) revisions: Vec<Revision>,
    pub(in crate::server::tenant_provisioning) replicas: Vec<(String, String)>,
}

pub(in crate::server::tenant_provisioning) trait FleetReadSource:
    sealed::Source
{
    fn read_fleet(&self, request: &Request) -> Result<Read<PlatformFleet>, ApiError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct ArchiveScope {
    pub(in crate::server::tenant_provisioning) account: String,
    pub(in crate::server::tenant_provisioning) container: String,
    pub(in crate::server::tenant_provisioning) coordination_container: Option<String>,
    pub(in crate::server::tenant_provisioning) prefix: String,
}

impl ArchiveScope {
    fn matches(&self, archive: &Archive) -> bool {
        self.account == archive.account
            && self.container == archive.container
            && self.coordination_container == archive.coordination_container
            && self.prefix == archive.prefix
    }
}

/// Independent verifier's observations of the writer and actual replica serving
/// state, not the replica's declaration that it is healthy/current.
pub(in crate::server::tenant_provisioning) struct ServingState {
    pub(in crate::server::tenant_provisioning) archive: ArchiveScope,
    pub(in crate::server::tenant_provisioning) target_generation: u64,
    pub(in crate::server::tenant_provisioning) authority: authority::Record,
    pub(in crate::server::tenant_provisioning) replicas: Vec<ReplicaStatus>,
}

pub(in crate::server::tenant_provisioning) trait ServingReadSource:
    sealed::Source
{
    /// Inventory names are candidates for matching a probe, not evidence
    /// that any of them actually answered.
    fn read_serving(
        &self,
        request: &Request,
        fleet: &PlatformFleet,
    ) -> Result<Read<ServingState>, ApiError>;
}

pub(super) struct ScopeProof {
    binding: Binding,
    subject: Subject,
    lease: Lease,
}

pub(super) struct FleetProof {
    binding: Binding,
    permission_subject: Subject,
    leases: [Lease; 3],
    consumed: Cell<bool>,
    observed_at: Option<Duration>,
}

pub(in crate::server::tenant_provisioning) fn unproven() -> ApiError {
    conflict(
        "reader_evidence_unproven",
        "independent reader evidence is missing, incomplete, expired or bound elsewhere",
    )
}

fn guid(value: &str) -> bool {
    reader_inputs::guid(value)
        && !value.bytes().any(|b| b.is_ascii_uppercase())
        && value != "00000000-0000-0000-0000-000000000000"
}

fn same_identity(a: &Identity, b: &Identity) -> bool {
    a.resource_id.eq_ignore_ascii_case(&b.resource_id) && a.client_id == b.client_id
}

fn same_subject(a: &Subject, b: &Subject) -> bool {
    same_identity(&a.identity, &b.identity)
        && a.directory_tenant == b.directory_tenant
        && a.principal == b.principal
}

fn expected_permissions(binding: &Binding) -> BTreeSet<Permission> {
    let archive = &binding.archive;
    let coordination = archive
        .coordination_container
        .as_ref()
        .unwrap_or(&archive.container);
    let mut permissions = BTreeSet::new();
    for container in [&archive.container, coordination] {
        for access in [Access::Read, Access::List] {
            permissions.insert(Permission {
                account: archive.account.clone(),
                container: container.clone(),
                path: archive.prefix.clone(),
                access,
            });
        }
    }
    if let Some(control) = &archive.control_projection {
        permissions.insert(Permission {
            account: control.account.clone(),
            container: control
                .coordination_container
                .as_ref()
                .unwrap_or(&control.container)
                .clone(),
            path: format!("{}{}", control.prefix, binding.control_object),
            access: Access::ReadObject,
        });
    }
    for access in [Access::Write, Access::Add, Access::Delete] {
        permissions.insert(Permission {
            account: archive.account.clone(),
            container: coordination.clone(),
            path: format!("{}reader-pins/", archive.prefix),
            access,
        });
    }
    permissions
}

#[cfg(test)]
pub(in crate::server::tenant_provisioning) mod tests;

pub(in crate::server::tenant_provisioning) mod https;
pub(in crate::server::tenant_provisioning) mod probe;
pub(in crate::server::tenant_provisioning) mod providers;

/// Only an authenticated effective-permission read can mint a usable scope.
pub(in crate::server::tenant_provisioning) fn collect_scope(
    binding: &Binding,
    source: &dyn EffectivePermissionSource,
) -> Result<PinScope, ApiError> {
    let request = Request::new(binding)?;
    let started = monotonic().ok_or_else(unproven)?;
    let read = source.read_effective(&request)?;
    let lease = read.check(&request, started)?;
    let access = read.value;
    let rights: BTreeSet<_> = access.permissions.iter().cloned().collect();
    if access.target_generation != binding.target_generation
        || !binding.identity.valid()
        || binding.identity.nil_client()
        || !same_identity(&access.subject.identity, &binding.identity)
        || !guid(&access.subject.directory_tenant)
        || !guid(&access.subject.principal)
        || rights.len() != access.permissions.len()
        || rights != expected_permissions(binding)
    {
        return Err(unproven());
    }
    Ok(PinScope {
        collected: Some(ScopeProof {
            binding: binding.clone(),
            subject: access.subject,
            lease,
        }),
    })
}

#[derive(PartialEq, Eq)]
struct FleetInventory<'a> {
    revisions: BTreeMap<&'a str, &'a Revision>,
    replicas: BTreeMap<&'a str, &'a str>,
}

fn fleet_inventory<'a>(
    fleet: &'a PlatformFleet,
    scope: &ScopeProof,
) -> Result<FleetInventory<'a>, ApiError> {
    let binding = &scope.binding;
    let mut revisions = BTreeMap::new();
    let mut active = fleet.revisions.iter().filter(|r| r.active);
    let revision = active.next().ok_or_else(unproven)?;
    if fleet.target_generation != binding.target_generation
        || !same_subject(&fleet.subject, &scope.subject)
        || !fleet.app.eq_ignore_ascii_case(&binding.app)
        || fleet.config_digest != binding.config_digest
        || fleet.delivery_generation != binding.delivery_generation
        || !fleet
            .revisions
            .iter()
            .all(|r| !r.name.is_empty() && revisions.insert(r.name.as_str(), r).is_none())
        || active.next().is_some()
        || revision.config_digest != binding.config_digest
    {
        return Err(unproven());
    }
    let mut replicas = BTreeMap::new();
    if fleet.replicas.is_empty()
        || !fleet.replicas.iter().all(|(name, rev)| {
            !name.is_empty()
                && rev == &revision.name
                && replicas.insert(name.as_str(), rev.as_str()).is_none()
        })
    {
        return Err(unproven());
    }
    Ok(FleetInventory {
        revisions,
        replicas,
    })
}

/// Called only after ARM readback. The independent serving sweep must match
/// the same complete platform inventory read before and after the sweep.
pub(in crate::server::tenant_provisioning) fn collect_fleet(
    scope: &PinScope,
    app: &str,
    platform: &dyn FleetReadSource,
    serving: &dyn ServingReadSource,
) -> Result<FleetObservation, ApiError> {
    let scope = scope.collected.as_ref().ok_or_else(unproven)?;
    scope.lease.check()?;
    let binding = &scope.binding;
    if !binding.app.eq_ignore_ascii_case(app) {
        return Err(unproven());
    }
    let request = Request::new(binding)?;
    let started = monotonic().ok_or_else(unproven)?;
    let observed_at = Some(started);
    let fleet = platform.read_fleet(&request)?;
    let fleet_lease = fleet.check(&request, started)?;
    let inventory = fleet_inventory(&fleet.value, scope)?;
    scope.lease.check()?;
    fleet_lease.check()?;
    let started = monotonic().ok_or_else(unproven)?;
    let state = serving.read_serving(&request, &fleet.value)?;
    let state_lease = state.check(&request, started)?;
    let state = state.value;
    let observed: BTreeMap<_, _> = state
        .replicas
        .iter()
        .map(|r| (r.replica.as_str(), r.revision.as_str()))
        .collect();
    let head = state.authority.head.as_ref().ok_or_else(unproven)?;
    if state.target_generation != binding.target_generation
        || !state.archive.matches(&binding.archive)
        || state.authority.validate().is_err()
        || state.authority.phase != authority::Phase::Serving
        || state.authority.lineage != format!("{:016x}", binding.lineage)
        || Some(state.authority.epoch) != binding.epoch
        || observed.len() != state.replicas.len()
        || inventory.replicas != observed
        || state.replicas.iter().any(|r| {
            !r.app.eq_ignore_ascii_case(&binding.app)
                || r.set_id != head.set_id
                || r.applied_sequence != head.sequence
                || r.lineage != binding.lineage
                || r.binding_generation != binding.binding_generation
                || Some(r.epoch) != binding.epoch
                || r.failed
                || r.bound_ms != binding.staleness_bound_ms
        })
    {
        return Err(unproven());
    }
    within_bounds(&state.replicas, observed_at)?;
    scope.lease.check()?;
    fleet_lease.check()?;
    state_lease.check()?;

    let recheck = Request::new(binding)?;
    if recheck.nonce() == request.nonce() {
        return Err(unproven());
    }
    let started = monotonic().ok_or_else(unproven)?;
    let confirmed = platform.read_fleet(&recheck)?;
    let confirmed_lease = confirmed.check(&recheck, started)?;
    if confirmed.version != fleet.version || fleet_inventory(&confirmed.value, scope)? != inventory
    {
        return Err(unproven());
    }
    within_bounds(&state.replicas, observed_at)?;
    scope.lease.check()?;
    let leases = [fleet_lease, state_lease, confirmed_lease];
    for lease in &leases {
        lease.check()?;
    }
    Ok(FleetObservation {
        authority: state.authority,
        replicas: state.replicas,
        collected: Some(FleetProof {
            binding: binding.clone(),
            permission_subject: scope.subject.clone(),
            leases,
            consumed: Cell::new(false),
            observed_at,
        }),
    })
}

impl PinScope {
    pub(in crate::server::tenant_provisioning) fn check_reader(
        &self,
        objects: &Objects,
        intent: &Intent,
        fence: &Fence,
        stored: &archive_target::Reader,
        resolved: &reader_inputs::Resolved,
    ) -> Result<(), ApiError> {
        if self.collected.is_some() {
            let binding = Binding::from_resolved(objects, intent, fence, stored, resolved)?;
            self.check_binding(&binding)?;
        }
        Ok(())
    }

    pub(in crate::server::tenant_provisioning) fn check_binding(
        &self,
        binding: &Binding,
    ) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected {
            proof.lease.check()?;
            if &proof.binding != binding {
                return Err(unproven());
            }
        }
        Ok(())
    }

    pub(in crate::server::tenant_provisioning) fn check(
        &self,
        intent: &Intent,
        fence: &Fence,
    ) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected {
            proof.lease.check()?;
            proof.binding.check(intent, fence)?;
        }
        Ok(())
    }

    pub(super) fn check_app(&self, desired: &Desired) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected
            && (!proof.binding.app.eq_ignore_ascii_case(&desired.resource)
                || proof.binding.config_digest != desired.config_digest)
        {
            return Err(unproven());
        }
        Ok(())
    }

    pub(super) fn check_route(&self, route: &Route) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected {
            proof.binding.route(route)?;
        }
        Ok(())
    }

    pub(super) fn check_pin_recovery(&self) -> Result<(), ApiError> {
        if self.collected.is_some() {
            return Err(conflict(
                "pin_recovery_target_unproven",
                "the pin store has no authenticated target binding; a collected scope cannot authorize recovery",
            ));
        }
        Ok(())
    }
}

impl FleetObservation {
    pub(super) fn check_route(&self, route: &Route) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected {
            proof.binding.route(route)?;
        }
        Ok(())
    }

    pub(super) fn check(
        &self,
        scope: &PinScope,
        intent: &Intent,
        fence: &Fence,
    ) -> Result<(), ApiError> {
        match (&self.collected, &scope.collected) {
            (Some(fleet), Some(scope)) => {
                fleet.binding.check(intent, fence)?;
                if fleet.binding != scope.binding
                    || fleet.permission_subject != scope.subject
                    || fleet.consumed.replace(true)
                {
                    return Err(unproven());
                }
                self.current()
            }
            (None, None) if cfg!(test) => Ok(()),
            _ => Err(unproven()),
        }
    }

    pub(super) fn current(&self) -> Result<(), ApiError> {
        if let Some(proof) = &self.collected {
            for lease in &proof.leases {
                lease.check()?;
            }
            within_bounds(&self.replicas, proof.observed_at)?;
        }
        Ok(())
    }
}
