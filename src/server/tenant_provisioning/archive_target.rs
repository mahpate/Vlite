//! design-tenant-provisioning: the trusted create-time archive target
//! binding (per tenant and target generation).
//!
//! A create request may name its tenant's writer archive (`archive_target`:
//! account, data and coordination containers, prefix, the writer-side
//! user-assigned identities and a target generation). It is validated and
//! retained in the intent under the request digest, and [`bind`] then
//! writes one create-only record,
//! `{prefix}/archive-targets/{tenant}/g{generation}.json`, binding exactly
//! that target to the tenant the control plane allocated, the operation and
//! its request digest. A retry or restart re-derives the same bytes from the
//! stored intent and accepts only an exact readback; any other record there
//! is a create-only conflict (`archive_target_conflict`).
//!
//! The record, not any later request, is the authority. Its consumers
//! reload it from the store and re-derive it from the create intent it
//! names, refusing before any claim, adapter or cloud call:
//!
//! - the writer worker ([`writer`]): the record of its own create must
//!   exist (`archive_target_unbound`), equal its intent byte for byte
//!   (`archive_target_mismatch`, malformed `operation_state_invalid`) and be
//!   the tenant's newest generation (`archive_target_stale`), and every
//!   identity an owned app declares must be a bound writer identity
//!   (`archive_target_identity_mismatch`);
//! - the reader worker ([`for_tenant`]): the tenant's newest record, checked
//!   the same way against the create intent it names, becomes the
//!   [`Archive`] of the reader evidence; a `set_readers` request never
//!   supplies one. A reader additionally needs the create's deployment
//!   link and its `control_projection` (the reader control target, bound in
//!   the same record, in containers isolated from the archive's);
//!   [`reader_inputs::resolve`] then accepts a reader control target only
//!   if it names exactly that projection;
//! - the HA writer-secret materializer ([`writer_secret_with_custody`], CLI
//!   `tenant-deployment archive-target`): the same checks as the writer
//!   worker, rendered for `secret-materialization.ps1` to compare its
//!   writer archive-target secret against before any plan or intent.
//!
//! A binding is a declaration of where the tenant's archive is, never proof
//! that it exists, that the identities may reach it, or that any secret
//! holds a matching target file. It grants nothing and dispatches nothing.
use super::*;
use crate::server::cloud_backup::{AuthMode, Target};
use reader_inputs::{Approval, Archive, Identity, ProjectionTarget};

const SCHEMA: &str = "vlite.archive-target-binding/1";
const MAX_GENERATION: u64 = 1_000_000;
const MAX_WRITER_IDENTITIES: usize = 16;
const LINK_SCHEMA: &str = "vlite.deployment-tenant-link/1";
const MAX_DEPLOYMENT_ID: usize = 64;

/// The tenant's writer archive as named at create time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ArchiveTarget {
    /// The target generation, `1..=1000000`.
    pub(super) generation: u64,
    pub(super) account: String,
    pub(super) container: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) coordination_container: Option<String>,
    pub(super) prefix: String,
    /// Every writer-side user-assigned identity that can write the archive.
    pub(super) writer_identities: Vec<Identity>,
    /// The HA deployment (deploy.ps1 `DeploymentId`) that hosts this
    /// tenant's writer, linked create-only to the tenant at acceptance
    /// ([`bind`]). Absent: no deployment may resolve this tenant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) deployment_id: Option<String>,
    /// Where the tenant's readers read its control projection, bound in
    /// the same record. Absent: no reader resolves this tenant. Boxed to
    /// keep `Payload::Create` small.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) control_projection: Option<Box<ProjectionTarget>>,
    /// An operator-selected first reader, not a fleet approval. Only the
    /// dedicated Create handler can add this to the immutable target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) dedicated_reader: Option<Box<DedicatedReader>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DedicatedReader {
    pub(super) profile_id: String,
    pub(super) operation_id: String,
    pub(super) idempotency_key_digest: String,
    pub(super) identity: Identity,
    pub(super) environment_default_domain: String,
    pub(super) min_replicas: u32,
    pub(super) max_replicas: u32,
    pub(super) capacity_bytes: u64,
}

/// deploy.ps1's `DeploymentId` grammar (a private state path component),
/// bounded; it is also the deployment link's object name.
fn deployment_id_valid(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=MAX_DEPLOYMENT_ID).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        && !id.ends_with('.')
}

impl ArchiveTarget {
    /// The storage grammar of a managed-identity target at the account's
    /// default endpoint, and one to sixteen distinct writer identities.
    pub(super) fn valid(&self) -> bool {
        let identities = &self.writer_identities;
        let distinct = identities.iter().enumerate().all(|(i, identity)| {
            identities[..i]
                .iter()
                .all(|earlier| !identity.shares(earlier))
        });
        let target = Target {
            account: self.account.clone(),
            container: self.container.clone(),
            coordination_container: self.coordination_container.clone(),
            prefix: self.prefix.clone(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: identities
                .first()
                .map(|identity| identity.client_id.clone()),
        };
        (1..=MAX_GENERATION).contains(&self.generation)
            && (1..=MAX_WRITER_IDENTITIES).contains(&identities.len())
            && identities.iter().all(Identity::valid)
            && distinct
            && target.validate().is_ok()
            && self
                .deployment_id
                .as_deref()
                .is_none_or(deployment_id_valid)
            && self
                .control_projection
                .as_deref()
                .is_none_or(|projection| self.projection_valid(projection, &target))
    }

    /// The control projection is a storage target of the same grammar
    /// whose containers share none of the archive's (in the same account):
    /// readers never read their control state from the writer archive.
    fn projection_valid(&self, projection: &ProjectionTarget, archive: &Target) -> bool {
        let target = Target {
            account: projection.account.clone(),
            container: projection.container.clone(),
            coordination_container: projection.coordination_container.clone(),
            prefix: projection.prefix.clone(),
            ..archive.clone()
        };
        target.validate().is_ok() && !target.shares_container(archive)
    }

    /// A container's Blob namespace is independent of its declared role.
    /// Validated prefixes end in '/', so starts_with compares whole segments.
    fn blob_roots(&self) -> Vec<String> {
        let mut roots = Vec::with_capacity(4);
        let mut add = |account: &str, data: &str, coordination: Option<&str>, prefix: &str| {
            for container in std::iter::once(data).chain(coordination) {
                roots.push(format!("{account}/{container}/{prefix}"));
            }
        };
        add(
            &self.account,
            &self.container,
            self.coordination_container.as_deref(),
            &self.prefix,
        );
        if let Some(control) = &self.control_projection {
            add(
                &control.account,
                &control.container,
                control.coordination_container.as_deref(),
                &control.prefix,
            );
        }
        roots
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    tenant_id: String,
    operation_id: String,
    request_digest: String,
    target: ArchiveTarget,
}

fn name(ops: &Operations, tenant: &str, generation: u64) -> String {
    format!("{}g{generation}.json", root(ops, tenant))
}

/// The create-only deployment-to-tenant link: which accepted create (and
/// so which tenant, request digest and target generation) a deployment's
/// writer archive is bound to. Written by [`bind`] after the archive record.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    schema: String,
    deployment_id: String,
    tenant_id: String,
    operation_id: String,
    request_digest: String,
    generation: u64,
}

fn link_name(ops: &Operations, deployment: &str) -> String {
    format!("{}/deployment-links/{deployment}.json", ops.prefix)
}

/// The create intent's deployment and the exact link bytes it binds.
fn expected_link(intent: &Intent) -> Option<(&str, Vec<u8>)> {
    let (target, _) = expected(intent)?;
    let deployment = target.deployment_id.as_deref()?;
    let link = Link {
        schema: LINK_SCHEMA.to_owned(),
        deployment_id: deployment.to_owned(),
        tenant_id: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        request_digest: intent.request_digest.clone(),
        generation: target.generation,
    };
    let bytes = serde_json::to_vec(&link).expect("a plain record serializes");
    Some((deployment, bytes))
}

fn link_unbound() -> ApiError {
    conflict(
        "deployment_link_unbound",
        "no accepted create links this deployment to a tenant; nothing is resolved",
    )
}

fn link_mismatch() -> ApiError {
    conflict(
        "deployment_link_mismatch",
        "the deployment link does not match the create intent it names",
    )
}

fn link_conflict() -> ApiError {
    conflict(
        "deployment_link_conflict",
        "this deployment is already linked to another tenant's create",
    )
}

fn root(ops: &Operations, tenant: &str) -> String {
    format!("{}/archive-targets/{tenant}/", ops.prefix)
}

/// The create intent's target and the exact record bytes it binds.
fn expected(intent: &Intent) -> Option<(&ArchiveTarget, Vec<u8>)> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    else {
        return None;
    };
    let record = Record {
        schema: SCHEMA.to_owned(),
        tenant_id: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        request_digest: intent.request_digest.clone(),
        target: target.clone(),
    };
    let bytes = serde_json::to_vec(&record).expect("a plain record serializes");
    Some((target, bytes))
}

fn unbound() -> ApiError {
    conflict(
        "archive_target_unbound",
        "no archive target is bound to this tenant at create time; nothing is provisioned",
    )
}

fn mismatch() -> ApiError {
    conflict(
        "archive_target_mismatch",
        "the bound archive target record does not match the tenant's create intent",
    )
}

/// Refuses a create whose writer profile declares an identity on an owned
/// app other than a named writer identity (before anything is retained).
pub(super) fn check_submission(payload: &Payload, profile: &[u8]) -> Result<(), ApiError> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = payload
    else {
        return Ok(());
    };
    identities(&aca::Profile::parse(profile)?, target)
}

/// ITEM-010: a linked generated installer keeps any `tenants/` archive or
/// control prefix inside its own `tenants/<deployment_id>/`, compared by
/// whole segment (the prefix grammar admits no normalization). Deeper
/// prefixes and any storage account are allowed. `paired` reader trust
/// requires both prefixes there; an unpaired create keeps legacy prefixes
/// outside `tenants/`. Callers check before anything is retained.
pub(super) fn check_namespace(target: &ArchiveTarget, paired: bool) -> Result<(), ApiError> {
    let Some(deployment) = target.deployment_id.as_deref() else {
        return Ok(());
    };
    let namespace = format!("tenants/{deployment}/");
    let owned = |prefix: &str| {
        prefix.starts_with(&namespace) || !(paired || prefix.starts_with("tenants/"))
    };
    let control = target.control_projection.as_deref();
    if owned(&target.prefix) && control.is_none_or(|projection| owned(&projection.prefix)) {
        return Ok(());
    }
    Err(conflict(
        "archive_target_namespace_mismatch",
        if paired {
            "paired reader trust requires the archive and control prefixes under tenants/<deployment_id>/"
        } else {
            "a linked generated installer's tenants/ prefixes must be under its own tenants/<deployment_id>/"
        },
    ))
}

/// Only the legacy static layout lacks an exclusive deployment segment.
/// Scan before retention and again before the storage receipt. The later
/// of two immutable intent writes must see the earlier in its second scan
/// (strongly consistent listing). Both may refuse, never both proceed.
pub(super) fn check_static(
    ops: &Operations,
    target: &ArchiveTarget,
    own: Option<&Intent>,
) -> Result<(), ApiError> {
    if target.deployment_id.is_none()
        || (target.prefix.starts_with("tenants/")
            && target
                .control_projection
                .as_ref()
                .is_none_or(|c| c.prefix.starts_with("tenants/")))
    {
        return Ok(());
    }
    let roots = target.blob_roots();
    // An interrupted bind can be completed by replay. Reserve from the
    // intent even if its binding is absent, and reject orphaned bindings.
    // List bindings first: each must already have a durable intent.
    let mut bindings: BTreeSet<_> = ops
        .store
        .list(&format!("{}/archive-targets/", ops.prefix))
        .map_err(|_| unavailable())?
        .into_iter()
        .collect();
    let page = ops.ids(None, OPERATION_LIST_MAX_OBJECTS)?;
    if page.next_after.is_some() {
        return Err(unavailable());
    }
    let mut seen = own.is_none();
    for id in page.ids {
        let intent = ops.read_intent(&id)?.ok_or_else(state_invalid)?;
        if !is_hex(&intent.tenant_id, 32)
            || sha256_hex(&serde_json::to_vec(&intent.payload).map_err(|_| state_invalid())?)
                != intent.request_digest
        {
            return Err(state_invalid());
        }
        let Some((other, expected)) = expected(&intent) else {
            continue;
        };
        if !other.valid() {
            return Err(state_invalid());
        }
        let path = name(ops, &intent.tenant_id, other.generation);
        let bound = bindings.remove(&path);
        if bound && ops.get(&path)?.ok_or_else(unbound)?.0 != expected {
            return Err(mismatch());
        }
        if Some(&intent) == own {
            seen = bound;
            continue;
        }
        if other.blob_roots().iter().any(|other| {
            roots
                .iter()
                .any(|root| root.starts_with(other) || other.starts_with(root))
        }) {
            return Err(conflict(
                "archive_target_conflict",
                "the installer's archive or control prefix overlaps another tenant binding",
            ));
        }
    }
    if !bindings.is_empty() {
        return Err(mismatch());
    }
    if !seen {
        return Err(unbound());
    }
    Ok(())
}

/// Every identity an owned container app's body declares must be one of
/// the bound writer identities (resource IDs compared ASCII
/// case-insensitively). A body declaring none is not compared.
fn identities(profile: &aca::Profile, target: &ArchiveTarget) -> Result<(), ApiError> {
    let refused = || {
        conflict(
            "archive_target_identity_mismatch",
            "an owned writer app declares an identity that is not a bound writer identity",
        )
    };
    for desired in profile.resources() {
        if !desired.app || desired.ownership != aca::Ownership::Owned {
            continue;
        }
        let Some(identity) = profile
            .bodies()
            .get(&desired.resource)
            .and_then(|body| body.get("identity"))
        else {
            continue;
        };
        let declared = identity
            .get("userAssignedIdentities")
            .and_then(Value::as_object)
            .ok_or_else(refused)?;
        let bound = |id: &String| {
            target
                .writer_identities
                .iter()
                .any(|writer| writer.resource_id.eq_ignore_ascii_case(id))
        };
        if !declared.keys().all(bound) {
            return Err(refused());
        }
    }
    Ok(())
}

/// Preflights a new create (`operation_id`) naming a deployment already
/// linked to another operation: one deployment hosts one tenant's writer,
/// and a replayed or rebinding create cannot take it over. The intent is
/// persisted before the create-only link, so a concurrent loser can remain
/// stored but unbound; [`bind`] refuses it and every consumer fails closed.
pub(super) fn check_link(
    ops: &Operations,
    payload: &Payload,
    operation_id: &str,
) -> Result<(), ApiError> {
    let Payload::Create {
        archive_target:
            Some(ArchiveTarget {
                deployment_id: Some(deployment),
                ..
            }),
        ..
    } = payload
    else {
        return Ok(());
    };
    match ops.get(&link_name(ops, deployment))? {
        None => Ok(()),
        Some((stored, _)) => match Operations::parse::<Link>(&stored) {
            Ok(link) if link.operation_id == operation_id => Ok(()),
            _ => Err(link_conflict()),
        },
    }
}

/// The strictly parsed link stored at `deployment`, if any.
fn stored_link(ops: &Operations, deployment: &str) -> Result<Option<(Link, Vec<u8>)>, ApiError> {
    let Some((stored, _)) = ops.get(&link_name(ops, deployment))? else {
        return Ok(None);
    };
    let link: Link = Operations::parse(&stored)?;
    if link.schema != LINK_SCHEMA
        || !is_hex(&link.tenant_id, 32)
        || !is_hex(&link.operation_id, 32)
        || !is_hex(&link.request_digest, 64)
    {
        return Err(state_invalid());
    }
    Ok(Some((link, stored)))
}

/// A create naming a deployment is linked by exactly its expected bytes.
fn verify_link(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    let Some((deployment, bytes)) = expected_link(intent) else {
        return Ok(());
    };
    let (_, stored) = stored_link(ops, deployment)?.ok_or_else(link_unbound)?;
    if stored != bytes {
        return Err(link_mismatch());
    }
    Ok(())
}

/// Writes (or exactly re-reads) the binding of a create `intent` that names
/// a target; does nothing for any other intent.
pub(super) fn bind(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    let Some((target, bytes)) = expected(intent) else {
        return Ok(());
    };
    let name = name(ops, &intent.tenant_id, target.generation);
    if !ops.create(&name, &bytes)? {
        let (stored, _) = ops.get(&name)?.ok_or_else(indeterminate)?;
        if stored != bytes {
            return Err(conflict(
                "archive_target_conflict",
                "a different archive target is already bound to this tenant and generation",
            ));
        }
    }
    bind_link(ops, intent)
}

/// Creates (or exactly re-reads) the deployment link of a create naming a
/// deployment; a link to anything else is never overwritten.
fn bind_link(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    let Some((deployment, bytes)) = expected_link(intent) else {
        return Ok(());
    };
    let name = link_name(ops, deployment);
    if ops.create(&name, &bytes)? {
        return Ok(());
    }
    let (stored, _) = ops.get(&name)?.ok_or_else(indeterminate)?;
    if stored != bytes {
        return Err(link_conflict());
    }
    Ok(())
}

/// The record at `(tenant, generation)` equals `intent`'s exactly and no
/// newer generation is bound for the tenant.
fn verify(ops: &Operations, intent: &Intent) -> Result<Archive, ApiError> {
    let (target, bytes) = expected(intent).ok_or_else(unbound)?;
    let (stored, _) = ops
        .get(&name(ops, &intent.tenant_id, target.generation))?
        .ok_or_else(unbound)?;
    if stored != bytes {
        let record: Record = Operations::parse(&stored)?;
        if record.schema != SCHEMA {
            return Err(state_invalid());
        }
        return Err(mismatch());
    }
    if newest(ops, &intent.tenant_id)? != Some(target.generation) {
        return Err(conflict(
            "archive_target_stale",
            "a newer archive target generation is bound to this tenant",
        ));
    }
    verify_link(ops, intent)?;
    Ok(Archive {
        tenant_id: intent.tenant_id.clone(),
        account: target.account.clone(),
        container: target.container.clone(),
        coordination_container: target.coordination_container.clone(),
        prefix: target.prefix.clone(),
        writer_identities: target.writer_identities.clone(),
        control_projection: target.control_projection.as_deref().cloned(),
    })
}

/// The newest bound generation of `tenant`; any other object under its
/// root is invalid state.
fn newest(ops: &Operations, tenant: &str) -> Result<Option<u64>, ApiError> {
    let root = root(ops, tenant);
    let names = ops.store.list(&root).map_err(|_| unavailable())?;
    let mut newest = None;
    for name in names {
        let generation = name
            .strip_prefix(&root)
            .and_then(|rest| rest.strip_prefix('g'))
            .and_then(|rest| rest.strip_suffix(".json"))
            .filter(|digits| !digits.starts_with('0'))
            .and_then(|digits| digits.parse::<u64>().ok())
            .filter(|generation| (1..=MAX_GENERATION).contains(generation))
            .ok_or_else(state_invalid)?;
        newest = newest.max(Some(generation));
    }
    Ok(newest)
}

/// The readiness consumer (`tenant-deployment ready`): the create's own
/// bound target, checked exactly as every other consumer checks it.
pub(super) fn bound(ops: &Operations, intent: &Intent) -> Result<Archive, ApiError> {
    verify(ops, intent)
}

/// The writer consumer: the create's own bound target, checked against its
/// writer profile.
pub(super) fn writer(
    ops: &Operations,
    loaded: &Loaded,
    profile: &aca::Profile,
) -> Result<Archive, ApiError> {
    let archive = verify(ops, &loaded.intent)?;
    if let Payload::Create {
        archive_target: Some(target),
        ..
    } = &loaded.intent.payload
    {
        identities(profile, target)?;
    }
    Ok(archive)
}

/// The writer-secret consumer (`vlite-server tenant-deployment
/// archive-target --deployment <id>`): the create linked to `deployment` at
/// acceptance, its link and binding re-read from the authenticated
/// operation store and checked exactly as [`writer`] checks them against
/// the create's retained writer profile, rendered as the facts an HA writer
/// archive-target secret must carry. The caller names only the deployment;
/// the tenant and operation are the store's. An unlinked or malformed
/// deployment, a lost, tampered or rebound link, a create without a target,
/// a lost, tampered or stale record, or a profile identity outside the
/// binding refuses. The optional `writer_key` comes only from rereading
/// the committed private original; this function writes nothing.
/// `control_projection` is the record's reader control target, or null
/// when the create bound none (a writer still resolves; no reader does).
pub(super) fn writer_secret_with_custody(
    ops: &Operations,
    deployment: &str,
    custody: impl FnOnce() -> Result<seed::custody::Directory, ApiError>,
) -> Result<Value, ApiError> {
    let (loaded, profile, mut view) = linked_writer(ops, deployment)?;
    if profile.seed_key_version().is_some() {
        seed::storage::verify(ops, &profile, &loaded.intent)?;
        view["writer_key"] = custody()?
            .original(ops, &loaded, &profile, None)?
            .writer_binding();
    }
    Ok(view)
}

/// The authority chain of [`writer_secret_with_custody`], without custody:
/// the create linked to `deployment`, its resolved writer profile and the
/// value-free view. Writer key delivery rereads exactly this chain.
pub(super) fn linked_writer(
    ops: &Operations,
    deployment: &str,
) -> Result<(Loaded, aca::Profile, Value), ApiError> {
    // Also keeps a caller-chosen ID out of object names.
    if !deployment_id_valid(deployment) {
        return Err(link_unbound());
    }
    let (link, stored) = stored_link(ops, deployment)?.ok_or_else(link_unbound)?;
    if link.deployment_id != deployment {
        return Err(link_mismatch());
    }
    let loaded = match ops.load(&link.operation_id) {
        Ok(loaded) => loaded,
        Err(error) if error.code == "operation_not_found" => return Err(link_mismatch()),
        Err(error) => return Err(error),
    };
    let linked = expected_link(&loaded.intent)
        .is_some_and(|(id, bytes)| id == deployment && bytes == stored);
    if loaded.intent.kind() != Kind::Create || loaded.intent.tenant_id != link.tenant_id || !linked
    {
        return Err(link_mismatch());
    }
    let (target, _) = expected(&loaded.intent).ok_or_else(unbound)?;
    let profile = aca::Profile::resolve(&loaded)?;
    let archive = writer(ops, &loaded, &profile)?;
    let view = json!({
        "deployment_id": deployment,
        "tenant_id": archive.tenant_id,
        "operation_id": loaded.intent.operation_id,
        "request_digest": loaded.intent.request_digest,
        "generation": target.generation,
        "account": archive.account,
        "container": archive.container,
        "coordination_container": archive.coordination_container,
        "prefix": archive.prefix,
        "writer_identities": archive.writer_identities,
        "control_projection": archive.control_projection.as_ref().map(|p| json!({
            "account": p.account,
            "container": p.container,
            "coordination_container": p.coordination_container,
            "prefix": p.prefix,
        })),
    });
    Ok((loaded, profile, view))
}

#[cfg(test)]
fn writer_secret(ops: &Operations, deployment: &str) -> Result<Value, ApiError> {
    writer_secret_with_custody(ops, deployment, || seed::custody::Directory::open(None))
}
/// The reader consumer: the tenant's newest binding, re-derived from the
/// create intent it names. A reader also needs the create to have linked
/// its deployment (`deployment_link_unbound`) and bound a control
/// projection (`archive_target_projection_unbound`): the reader's control
/// target is that record's projection, never derived from the archive.
pub(super) fn for_tenant(ops: &Operations, tenant: &str) -> Result<Archive, ApiError> {
    binding(ops, tenant).map(|binding| binding.archive)
}

/// What [`for_tenant`] verified, with the verified create it names.
struct Binding {
    archive: Archive,
    deployment_id: String,
    generation: u64,
    /// The create the record names, re-derived and verified.
    loaded: Loaded,
}

fn binding(ops: &Operations, tenant: &str) -> Result<Binding, ApiError> {
    let generation = newest(ops, tenant)?.ok_or_else(unbound)?;
    let (stored, _) = ops
        .get(&name(ops, tenant, generation))?
        .ok_or_else(unbound)?;
    let record: Record = Operations::parse(&stored)?;
    if record.schema != SCHEMA || !is_hex(&record.operation_id, 32) {
        return Err(state_invalid());
    }
    if record.tenant_id != tenant || record.target.generation != generation {
        return Err(mismatch());
    }
    let loaded = match ops.load(&record.operation_id) {
        Ok(loaded) => loaded,
        Err(error) if error.code == "operation_not_found" => return Err(mismatch()),
        Err(error) => return Err(error),
    };
    let create = &loaded.intent;
    if create.tenant_id != tenant || create.kind() != Kind::Create {
        return Err(mismatch());
    }
    let archive = verify(ops, create)?;
    let Some((deployment, _)) = expected_link(create) else {
        return Err(link_unbound());
    };
    if archive.control_projection.is_none() {
        return Err(conflict(
            "archive_target_projection_unbound",
            "the tenant's create bound no control projection; no reader resolves",
        ));
    }
    Ok(Binding {
        deployment_id: deployment.to_owned(),
        generation,
        archive,
        loaded,
    })
}

impl Binding {
    fn operation_id(&self) -> &str {
        &self.loaded.intent.operation_id
    }

    fn request_digest(&self) -> &str {
        &self.loaded.intent.request_digest
    }

    /// The verified create's owned container apps, from its own retained
    /// writer profile (never a reader request or the reader inputs).
    fn writer_apps(&self) -> Result<(Vec<String>, bool), ApiError> {
        let profile = aca::Profile::resolve(&self.loaded)?;
        let Payload::Create {
            archive_target: Some(target),
            ..
        } = &self.loaded.intent.payload
        else {
            return Err(unbound());
        };
        identities(&profile, target)?;
        let apps = profile
            .resources()
            .iter()
            .filter(|desired| desired.app && desired.ownership == aca::Ownership::Owned)
            .map(|desired| desired.resource.clone())
            .collect();
        Ok((apps, profile.seed_key_version().is_some()))
    }
}

// ------------------------------------------------------- reader approval

const APPROVAL_SCHEMA: &str = "vlite.reader-approval/1";

/// An administrator's request to approve one exact reader input pair for
/// the tenant a deployment is linked to. The caller names the deployment
/// and target generation it believes it approves; both must be the
/// store's.
#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ApprovalRequest {
    pub(super) deployment_id: String,
    pub(super) generation: u64,
    pub(super) approval: Approval,
}

/// The create-only approval record, bound to the deployment, target
/// generation and create (operation and request digest) it was approved
/// against.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApprovalRecord {
    schema: String,
    deployment_id: String,
    generation: u64,
    create_operation_id: String,
    create_request_digest: String,
    approval: Approval,
}

/// Keyed by the tenant, generation and both approved digests (validated
/// hex, so never a path). Outside `archive-targets/`, so no generation
/// listing sees it.
fn approval_name(
    ops: &Operations,
    tenant: &str,
    generation: u64,
    profile: &str,
    scaling: &str,
) -> String {
    format!(
        "{}/reader-approvals/{tenant}/g{generation}/{profile}-{scaling}.json",
        ops.prefix
    )
}

fn approval_mismatch() -> ApiError {
    conflict(
        "reader_approval_mismatch",
        "the reader approval does not name the tenant's linked deployment, target generation and create",
    )
}

/// The CLI and live controller approval writer: binds `request`'s
/// approval create-only to the tenant
/// `request.deployment_id` is linked to, after rereading that link and the
/// tenant's binding exactly as [`for_tenant`] does. The request's
/// generation and the approval's tenant must be the store's. An identical
/// retry is a duplicate (`false`); any other record at the same digests
/// conflicts (`reader_approval_conflict`). It writes nothing else and
/// grants nothing: resolution still compares every approved field, and
/// every later gate is unchanged.
pub(super) fn approve_readers(
    ops: &Operations,
    request: &ApprovalRequest,
) -> Result<(Value, bool), ApiError> {
    let deployment = request.deployment_id.as_str();
    if !deployment_id_valid(deployment) {
        return Err(link_unbound());
    }
    let (link, _) = stored_link(ops, deployment)?.ok_or_else(link_unbound)?;
    if link.deployment_id != deployment {
        return Err(link_mismatch());
    }
    let binding = binding(ops, &link.tenant_id)?;
    let approval = &request.approval;
    if binding.deployment_id != deployment
        || binding.generation != request.generation
        || binding.operation_id() != link.operation_id
        || approval.tenant_id != link.tenant_id
    {
        return Err(approval_mismatch());
    }
    if !is_hex(&approval.reader_profile, 64) || !is_hex(&approval.scaling_rule, 64) {
        return Err(invalid(
            "a reader approval names its reader profile and scaling rule by SHA-256",
        ));
    }
    let record = ApprovalRecord {
        schema: APPROVAL_SCHEMA.to_owned(),
        deployment_id: binding.deployment_id.clone(),
        generation: binding.generation,
        create_operation_id: binding.operation_id().to_owned(),
        create_request_digest: binding.request_digest().to_owned(),
        approval: approval.clone(),
    };
    let bytes = serde_json::to_vec(&record).expect("a plain record serializes");
    let name = approval_name(
        ops,
        &link.tenant_id,
        binding.generation,
        &approval.reader_profile,
        &approval.scaling_rule,
    );
    // A historical nil-client approval is read-only, even if it disappears
    // between a retry's lookup and a conditional create.
    let replay_only = approval.identity.nil_client();
    let new = !replay_only && ops.create(&name, &bytes)?;
    if !new {
        let (stored, _) = ops.get(&name)?.ok_or_else(|| {
            if replay_only {
                invalid(NIL_CLIENT_ID)
            } else {
                indeterminate()
            }
        })?;
        if stored != bytes {
            return Err(conflict(
                "reader_approval_conflict",
                "another approval of these reader inputs is already bound",
            ));
        }
    }
    Ok((
        json!({
            "deployment_id": binding.deployment_id,
            "tenant_id": link.tenant_id,
            "generation": binding.generation,
            "operation_id": binding.operation_id(),
            "reader_profile": approval.reader_profile,
            "scaling_rule": approval.scaling_rule,
            "duplicate": !new,
        }),
        new,
    ))
}

/// What the reader worker consumes from the store for one reader change.
pub(super) struct Reader {
    pub(super) deployment_id: String,
    pub(super) encrypted: bool,
    pub(super) create_operation: String,
    pub(super) create_request_digest: String,
    pub(super) target_generation: u64,
    /// [`for_tenant`]'s archive.
    pub(super) archive: Archive,
    /// The verified create's owned container apps.
    pub(super) writer_apps: Vec<String>,
    /// The admin approval bound to this binding and the change's exact
    /// digests, if any (absent: resolution refuses).
    pub(super) approval: Option<Approval>,
}

/// The reader consumer: [`for_tenant`]'s verified binding, the writer apps
/// of the create it names, and the admin approval of `intent`'s present
/// fleet digests at that binding's generation, if one is stored. A stored
/// approval must name exactly that deployment, generation, create, tenant
/// and digests (`reader_approval_mismatch`; malformed
/// `operation_state_invalid`); its remaining fields are compared by
/// [`reader_inputs::resolve`]. Read-only.
pub(super) fn for_reader(ops: &Operations, intent: &Intent) -> Result<Reader, ApiError> {
    // The tenant's binding is checked before its profile is interpreted.
    let binding = binding(ops, &intent.tenant_id)?;
    let (writer_apps, encrypted) = binding.writer_apps()?;
    let approval = match &intent.payload {
        Payload::SetReaders {
            fleet:
                Fleet::Present {
                    reader_profile,
                    scaling_rule,
                    ..
                },
            ..
        } if is_hex(reader_profile, 64) && is_hex(scaling_rule, 64) => {
            let name = approval_name(
                ops,
                &intent.tenant_id,
                binding.generation,
                reader_profile,
                scaling_rule,
            );
            match ops.get(&name)? {
                None => None,
                Some((stored, _)) => {
                    let record: ApprovalRecord = Operations::parse(&stored)?;
                    if record.schema != APPROVAL_SCHEMA {
                        return Err(state_invalid());
                    }
                    if record.deployment_id != binding.deployment_id
                        || record.generation != binding.generation
                        || record.create_operation_id != binding.operation_id()
                        || record.create_request_digest != binding.request_digest()
                        || record.approval.tenant_id != intent.tenant_id
                        || record.approval.reader_profile != *reader_profile
                        || record.approval.scaling_rule != *scaling_rule
                    {
                        return Err(approval_mismatch());
                    }
                    Some(record.approval)
                }
            }
        }
        _ => None,
    };
    Ok(Reader {
        deployment_id: binding.deployment_id,
        encrypted,
        create_operation: binding.loaded.intent.operation_id,
        create_request_digest: binding.loaded.intent.request_digest,
        target_generation: binding.generation,
        archive: binding.archive,
        writer_apps,
        approval,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Memory, Op};
    use crate::server::control_state::ReadRouting;

    pub(in crate::server::tenant_provisioning) fn target(generation: u64) -> ArchiveTarget {
        ArchiveTarget {
            generation,
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
            writer_identities: vec![Identity {
                resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-writer".into(),
                client_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
            }],
            deployment_id: None,
            control_projection: None,
            dedicated_reader: None,
        }
    }

    pub(in crate::server::tenant_provisioning) const DEPLOYMENT: &str = "contoso-ha";

    /// The control-projection location [`linked`] binds: isolated from the
    /// archive's containers, in the same account.
    pub(in crate::server::tenant_provisioning) fn projection() -> ProjectionTarget {
        ProjectionTarget {
            account: "contosoarchive".into(),
            container: "control-projection".into(),
            coordination_container: Some("control-coordination".into()),
            prefix: "tenants/contoso/".into(),
        }
    }

    /// [`target`] linked to the HA deployment [`DEPLOYMENT`], binding its
    /// readers' control projection at [`projection`].
    pub(in crate::server::tenant_provisioning) fn linked(generation: u64) -> ArchiveTarget {
        ArchiveTarget {
            deployment_id: Some(DEPLOYMENT.into()),
            control_projection: Some(Box::new(projection())),
            ..target(generation)
        }
    }

    #[test]
    fn a_target_is_valid_only_within_its_grammar() {
        assert!(target(1).valid());
        let mut bad = vec![target(0), target(MAX_GENERATION + 1)];
        let mut t = target(1);
        t.account = "Not-An-Account".into();
        bad.push(t);
        let mut t = target(1);
        t.container = "x".into();
        bad.push(t);
        let mut t = target(1);
        t.writer_identities.clear();
        bad.push(t);
        let mut t = target(1);
        t.writer_identities[0].client_id = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE".into();
        bad.push(t);
        let mut t = target(1);
        let mut twin = t.writer_identities[0].clone();
        twin.client_id = "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee".into();
        twin.resource_id = twin.resource_id.to_ascii_uppercase();
        t.writer_identities.push(twin);
        bad.push(t);
        for t in bad {
            assert!(!t.valid(), "{t:?}");
        }
    }

    #[test]
    fn a_record_outside_the_generation_grammar_is_invalid_state() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), "ops");
        let tenant = "0123456789abcdef0123456789abcdef";
        assert_eq!(newest(&ops, tenant).unwrap(), None);
        for (file, ok) in [("g1.json", true), ("g10.json", true), ("g02.json", false)] {
            let memory = Arc::new(Memory::default());
            let ops = Operations::new(memory.clone(), "ops");
            memory
                .put(
                    &format!("ops/archive-targets/{tenant}/{file}"),
                    b"{}",
                    Cond::Create,
                )
                .unwrap();
            assert_eq!(newest(&ops, tenant).is_ok(), ok, "{file}");
        }
        assert_eq!(
            for_tenant(&ops, tenant).unwrap_err().code,
            "archive_target_unbound"
        );
    }

    const PREFIX: &str = "provisioning";
    const WRITER_MI: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-writer";
    const INIT: &[u8] = br#"{"dimension":"from-approved-profile"}"#;

    /// One owned writer app declaring `identity` (or none).
    fn profile_bytes(identity: Option<&str>) -> Vec<u8> {
        let mut body = json!({"location":"westus2","properties":{"environmentId":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env","configuration":{"activeRevisionsMode":"Single"},"template":{"containers":[{"name":"vlite","image":"example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000","resources":{"cpu":0.5,"memory":"1Gi"}}],"scale":{"minReplicas":1,"maxReplicas":1}}}});
        if let Some(id) = identity {
            body["identity"] = json!({"type":"UserAssigned","userAssignedIdentities":{id:{}}});
        }
        json!({"resources":[{"id":APP,"ownership":"owned","body":body}]})
            .to_string()
            .into_bytes()
    }

    const APP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer";

    fn payload(profile: &[u8], target: Option<ArchiveTarget>) -> Payload {
        Payload::Create {
            name: "contoso".into(),
            max_vectors: Some(1000),
            writer_profile: hex(&Sha256::digest(profile)),
            initialization: hex(&Sha256::digest(INIT)),
            resources: vec![APP.into()],
            secret_versions: vec!["archive-sas@3".into()],
            archive_target: target,
        }
    }

    fn accept(
        ops: &Operations,
        profile: &[u8],
        target: Option<ArchiveTarget>,
    ) -> Result<Intent, ApiError> {
        ops.accept(
            "admin",
            "onboard-contoso",
            &payload(profile, target),
            &[profile.to_vec(), INIT.to_vec()],
            1_700_000_000_000,
        )
        .map(|accepted| accepted.intent)
    }

    /// An accepted create bound to `target(1)` and its writer profile.
    pub(in crate::server::tenant_provisioning) fn bound()
    -> (Arc<Memory>, Operations, Intent, aca::Profile) {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(Some(WRITER_MI));
        let intent = accept(&ops, &bytes, Some(linked(1))).unwrap();
        (memory, ops, intent, aca::Profile::parse(&bytes).unwrap())
    }

    fn record(ops: &Operations, intent: &Intent, generation: u64) -> String {
        name(ops, &intent.tenant_id, generation)
    }

    /// Replaces the stored record at `generation` with `edit` of the
    /// expected one (no create-only path can do this: tamper).
    fn tamper(
        memory: &Memory,
        ops: &Operations,
        intent: &Intent,
        generation: u64,
        edit: impl FnOnce(&mut Value),
    ) {
        let mut value: Value = serde_json::from_slice(&expected(intent).unwrap().1).unwrap();
        edit(&mut value);
        let name = record(ops, intent, generation);
        let _ = memory.delete(&name);
        memory
            .put(&name, &serde_json::to_vec(&value).unwrap(), Cond::Create)
            .unwrap();
    }

    fn writer_code(ops: &Operations, intent: &Intent, profile: &aca::Profile) -> String {
        let loaded = ops.load(&intent.operation_id).unwrap();
        writer(ops, &loaded, profile).unwrap_err().code.to_string()
    }

    #[test]
    fn acceptance_binds_the_exact_record_and_a_restart_rereads_it() {
        let (memory, ops, intent, profile) = bound();
        let (stored, _) = ops.get(&record(&ops, &intent, 1)).unwrap().unwrap();
        assert_eq!(stored, expected(&intent).unwrap().1);
        let value: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(value["schema"], SCHEMA);
        assert_eq!(value["tenant_id"], intent.tenant_id.as_str());
        assert_eq!(value["operation_id"], intent.operation_id.as_str());
        assert_eq!(value["request_digest"], intent.request_digest.as_str());
        // A restarted control plane over the same store: the duplicate
        // retry re-reads the exact record instead of writing another.
        let restarted = Operations::new(memory.clone(), PREFIX);
        let again = accept(&restarted, &profile_bytes(Some(WRITER_MI)), Some(linked(1))).unwrap();
        assert_eq!(again.operation_id, intent.operation_id);
        let loaded = restarted.load(&intent.operation_id).unwrap();
        let archive = writer(&restarted, &loaded, &profile).unwrap();
        assert_eq!(archive, for_tenant(&restarted, &intent.tenant_id).unwrap());
        assert_eq!(archive.tenant_id, intent.tenant_id);
        assert_eq!(archive.account, "contosoarchive");
        assert_eq!(archive.writer_identities, target(1).writer_identities);
    }

    #[test]
    fn a_lost_bind_is_unbound_until_the_retry_completes_it() {
        let (memory, ops, intent, profile) = bound();
        memory.delete(&record(&ops, &intent, 1)).unwrap();
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_unbound"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_unbound"
        );
        accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(linked(1))).unwrap();
        assert!(writer(&ops, &ops.load(&intent.operation_id).unwrap(), &profile).is_ok());
    }

    #[test]
    fn a_tampered_record_conflicts_on_retry_and_mismatches_every_consumer() {
        let (memory, ops, intent, profile) = bound();
        tamper(&memory, &ops, &intent, 1, |v| {
            v["target"]["account"] = json!("otherarchive")
        });
        let retry = accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(linked(1))).unwrap_err();
        assert_eq!(
            (retry.status, retry.code),
            (StatusCode::CONFLICT, "archive_target_conflict")
        );
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_mismatch"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_mismatch"
        );
        // A record naming another tenant, another generation or another
        // operation is never the tenant's binding.
        let other = "fedcba9876543210fedcba9876543210";
        for edit in [
            Box::new(|v: &mut Value| v["tenant_id"] = json!(other)) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["target"]["generation"] = json!(7)),
            Box::new(|v: &mut Value| v["operation_id"] = json!("0".repeat(32))),
            Box::new(|v: &mut Value| v["request_digest"] = json!("0".repeat(64))),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(
                for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
                "archive_target_mismatch"
            );
            assert_eq!(
                writer_code(&ops, &intent, &profile),
                "archive_target_mismatch"
            );
        }
        for edit in [
            Box::new(|v: &mut Value| v["schema"] = json!("other/1")) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["extra"] = json!(true)),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(
                writer_code(&ops, &intent, &profile),
                "operation_state_invalid"
            );
        }
    }

    #[test]
    fn a_newer_generation_makes_the_create_binding_stale() {
        let (memory, ops, intent, profile) = bound();
        tamper(&memory, &ops, &intent, 2, |v| {
            v["target"]["generation"] = json!(2)
        });
        assert_eq!(writer_code(&ops, &intent, &profile), "archive_target_stale");
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_stale"
        );
    }

    #[test]
    fn an_invalid_or_mismatched_target_is_refused_before_anything_is_retained() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let mut invalid = target(1);
        invalid.prefix = "../escape".into();
        let error = accept(&ops, &profile_bytes(None), Some(invalid)).unwrap_err();
        assert_eq!(error.code, "operation_request_invalid");
        let other = WRITER_MI.replace("contoso-writer", "intruder");
        let error = accept(&ops, &profile_bytes(Some(&other)), Some(target(1))).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "archive_target_identity_mismatch")
        );
        assert!(memory.list("").unwrap().is_empty());
        // The identity is compared case-insensitively, and a body declaring
        // none is not compared.
        accept(
            &ops,
            &profile_bytes(Some(&WRITER_MI.to_ascii_uppercase())),
            Some(target(1)),
        )
        .unwrap();
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory, PREFIX);
        accept(&ops, &profile_bytes(None), Some(target(1))).unwrap();
    }

    fn secret_code(ops: &Operations, deployment: &str) -> String {
        writer_secret(ops, deployment).unwrap_err().code.to_string()
    }

    fn link(ops: &Operations) -> String {
        link_name(ops, DEPLOYMENT)
    }

    /// Replaces the stored link of [`DEPLOYMENT`] with `edit` of `intent`'s
    /// expected one (no create-only path can do this: tamper).
    fn tamper_link(
        memory: &Memory,
        ops: &Operations,
        intent: &Intent,
        edit: impl FnOnce(&mut Value),
    ) {
        let mut value: Value = serde_json::from_slice(&expected_link(intent).unwrap().1).unwrap();
        edit(&mut value);
        let name = link(ops);
        let _ = memory.delete(&name);
        memory
            .put(&name, &serde_json::to_vec(&value).unwrap(), Cond::Create)
            .unwrap();
    }

    /// Every consumer's refusal code for `intent`'s tenant and deployment.
    fn codes(ops: &Operations, intent: &Intent, profile: &aca::Profile) -> [String; 3] {
        [
            writer_code(ops, intent, profile),
            for_tenant(ops, &intent.tenant_id)
                .unwrap_err()
                .code
                .to_string(),
            secret_code(ops, DEPLOYMENT),
        ]
    }

    /// Accepts a second tenant's create (another key and name).
    fn accept_other(ops: &Operations, target: ArchiveTarget) -> Result<Intent, ApiError> {
        let profile = profile_bytes(Some(WRITER_MI));
        let mut payload = payload(&profile, Some(target));
        if let Payload::Create { name, .. } = &mut payload {
            *name = "fabrikam".into();
        }
        ops.accept(
            "admin",
            "onboard-fabrikam",
            &payload,
            &[profile, INIT.to_vec()],
            1_700_000_000_000,
        )
        .map(|accepted| accepted.intent)
    }

    #[test]
    fn acceptance_links_the_deployment_exactly_and_a_restart_rereads_it() {
        let (memory, ops, intent, _) = bound();
        let (stored, _) = ops.get(&link(&ops)).unwrap().unwrap();
        assert_eq!(stored, expected_link(&intent).unwrap().1);
        let value: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(
            value,
            json!({
                "schema": LINK_SCHEMA,
                "deployment_id": DEPLOYMENT,
                "tenant_id": intent.tenant_id,
                "operation_id": intent.operation_id,
                "request_digest": intent.request_digest,
                "generation": 1,
            })
        );
        // A restarted control plane replaying the same create re-reads the
        // exact link instead of writing another.
        let restarted = Operations::new(memory.clone(), PREFIX);
        let again = accept(&restarted, &profile_bytes(Some(WRITER_MI)), Some(linked(1))).unwrap();
        assert_eq!(again.operation_id, intent.operation_id);
        assert_eq!(restarted.get(&link(&restarted)).unwrap().unwrap().0, stored);
    }

    #[test]
    fn the_writer_secret_view_resolves_by_deployment_after_a_restart() {
        let (memory, _, intent, _) = bound();
        let restarted = Operations::new(memory.clone(), PREFIX);
        let view = writer_secret(&restarted, DEPLOYMENT).unwrap();
        assert_eq!(
            view,
            json!({
                "deployment_id": DEPLOYMENT,
                "tenant_id": intent.tenant_id,
                "operation_id": intent.operation_id,
                "request_digest": intent.request_digest,
                "generation": 1,
                "account": "contosoarchive",
                "container": "sets",
                "coordination_container": "coordination",
                "prefix": "tenants/contoso/",
                "writer_identities": [{
                    "resource_id": WRITER_MI,
                    "client_id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                }],
                // The same record's control projection, never the archive.
                "control_projection": {
                    "account": "contosoarchive",
                    "container": "control-projection",
                    "coordination_container": "control-coordination",
                    "prefix": "tenants/contoso/",
                },
            })
        );
        // Reading writes nothing.
        let before = memory.list("").unwrap();
        writer_secret(&restarted, DEPLOYMENT).unwrap();
        assert_eq!(memory.list("").unwrap(), before);
    }

    #[test]
    fn a_deployment_linked_to_one_create_refuses_another_before_anything_is_retained() {
        let (memory, ops, intent, _) = bound();
        let before: Vec<_> = memory
            .list("")
            .unwrap()
            .into_iter()
            .map(|name| (memory.raw(&name), name))
            .collect();
        let error = accept_other(&ops, linked(1)).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "deployment_link_conflict")
        );
        let after: Vec<_> = memory
            .list("")
            .unwrap()
            .into_iter()
            .map(|name| (memory.raw(&name), name))
            .collect();
        assert_eq!(after, before);
        assert_eq!(
            writer_secret(&ops, DEPLOYMENT).unwrap()["operation_id"],
            intent.operation_id.as_str()
        );
        // Another deployment links the second tenant independently.
        let mut other = linked(1);
        other.deployment_id = Some("fabrikam-ha".into());
        let fabrikam = accept_other(&ops, other).unwrap();
        assert_eq!(
            writer_secret(&ops, "fabrikam-ha").unwrap()["tenant_id"],
            fabrikam.tenant_id.as_str()
        );
    }

    #[test]
    fn a_lost_link_is_unbound_for_every_consumer_until_the_retry_completes_it() {
        let (memory, ops, intent, profile) = bound();
        memory.delete(&link(&ops)).unwrap();
        assert_eq!(
            codes(&ops, &intent, &profile),
            ["deployment_link_unbound"; 3]
        );
        accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(linked(1))).unwrap();
        assert!(writer_secret(&ops, DEPLOYMENT).is_ok());
        assert!(for_tenant(&ops, &intent.tenant_id).is_ok());
    }

    #[test]
    fn a_tampered_link_mismatches_every_consumer() {
        let (memory, ops, intent, profile) = bound();
        let other = "fedcba9876543210fedcba9876543210";
        for edit in [
            Box::new(|v: &mut Value| v["tenant_id"] = json!(other)) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["operation_id"] = json!("0".repeat(32))),
            Box::new(|v: &mut Value| v["request_digest"] = json!("0".repeat(64))),
            Box::new(|v: &mut Value| v["generation"] = json!(2)),
            Box::new(|v: &mut Value| v["deployment_id"] = json!("other-ha")),
        ] {
            tamper_link(&memory, &ops, &intent, edit);
            assert_eq!(
                codes(&ops, &intent, &profile),
                ["deployment_link_mismatch"; 3]
            );
        }
        for edit in [
            Box::new(|v: &mut Value| v["schema"] = json!("other/1")) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["extra"] = json!(true)),
            Box::new(|v: &mut Value| v["operation_id"] = json!("not-hex")),
        ] {
            tamper_link(&memory, &ops, &intent, edit);
            assert_eq!(
                codes(&ops, &intent, &profile),
                ["operation_state_invalid"; 3]
            );
        }
        // Restoring the exact bytes restores every consumer.
        let name = link(&ops);
        memory.delete(&name).unwrap();
        memory
            .put(&name, &expected_link(&intent).unwrap().1, Cond::Create)
            .unwrap();
        assert!(writer_secret(&ops, DEPLOYMENT).is_ok());
        assert!(writer(&ops, &ops.load(&intent.operation_id).unwrap(), &profile).is_ok());
    }

    #[test]
    fn a_link_rebound_to_another_tenant_s_create_mismatches() {
        let (memory, ops, intent, profile) = bound();
        let mut other = linked(1);
        other.deployment_id = Some("fabrikam-ha".into());
        let fabrikam = accept_other(&ops, other).unwrap();
        // The other create's own link, verbatim, under this deployment.
        let name = link(&ops);
        memory.delete(&name).unwrap();
        memory
            .put(&name, &expected_link(&fabrikam).unwrap().1, Cond::Create)
            .unwrap();
        assert_eq!(
            codes(&ops, &intent, &profile),
            ["deployment_link_mismatch"; 3]
        );
        // ... or with its deployment rewritten to this one.
        tamper_link(&memory, &ops, &fabrikam, |v| {
            v["deployment_id"] = json!(DEPLOYMENT)
        });
        assert_eq!(
            codes(&ops, &intent, &profile),
            ["deployment_link_mismatch"; 3]
        );
        assert!(writer_secret(&ops, "fabrikam-ha").is_ok());
    }

    #[test]
    fn the_writer_secret_view_refuses_a_lost_tampered_or_stale_binding() {
        let (memory, ops, intent, _) = bound();
        memory.delete(&record(&ops, &intent, 1)).unwrap();
        assert_eq!(secret_code(&ops, DEPLOYMENT), "archive_target_unbound");
        let other = "fedcba9876543210fedcba9876543210";
        for edit in [
            Box::new(|v: &mut Value| v["target"]["account"] = json!("otherarchive"))
                as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| v["target"]["prefix"] = json!("tenants/other/")),
            Box::new(|v: &mut Value| {
                v["target"]["writer_identities"][0]["client_id"] =
                    json!("bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee")
            }),
            Box::new(|v: &mut Value| v["target"]["deployment_id"] = json!("other-ha")),
            Box::new(|v: &mut Value| v["tenant_id"] = json!(other)),
            Box::new(|v: &mut Value| v["target"]["generation"] = json!(7)),
            Box::new(|v: &mut Value| v["request_digest"] = json!("0".repeat(64))),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(secret_code(&ops, DEPLOYMENT), "archive_target_mismatch");
        }
        tamper(&memory, &ops, &intent, 1, |v| {
            v["schema"] = json!("other/1")
        });
        assert_eq!(secret_code(&ops, DEPLOYMENT), "operation_state_invalid");
        let name = record(&ops, &intent, 1);
        memory.delete(&name).unwrap();
        memory
            .put(&name, &expected(&intent).unwrap().1, Cond::Create)
            .unwrap();
        assert!(writer_secret(&ops, DEPLOYMENT).is_ok());
        tamper(&memory, &ops, &intent, 2, |v| {
            v["target"]["generation"] = json!(2)
        });
        assert_eq!(secret_code(&ops, DEPLOYMENT), "archive_target_stale");
    }

    #[test]
    fn the_writer_secret_view_refuses_an_unlinked_or_malformed_deployment() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        // A create without a target, or with a target naming no deployment,
        // links nothing: no deployment resolves it.
        accept(&ops, &profile_bytes(None), None).unwrap();
        accept_other(&ops, target(1)).unwrap();
        for deployment in [DEPLOYMENT, "", "../x", "a/b", "x.", &"a".repeat(65)] {
            assert_eq!(secret_code(&ops, deployment), "deployment_link_unbound");
        }
        assert!(
            memory
                .list("")
                .unwrap()
                .iter()
                .all(|name| !name.contains("deployment-links"))
        );
    }

    #[test]
    fn a_deployment_outside_its_grammar_is_refused_before_anything_is_retained() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        for id in ["", "-x", ".x", "x.", "a/b", "a b", "../x", &"a".repeat(65)] {
            let mut t = linked(1);
            t.deployment_id = Some(id.into());
            assert!(!t.valid(), "{id}");
            let error = accept(&ops, &profile_bytes(None), Some(t)).unwrap_err();
            assert_eq!(error.code, "operation_request_invalid", "{id}");
        }
        assert!(memory.list("").unwrap().is_empty());
        let mut t = linked(1);
        t.deployment_id = Some(format!("A{}", "b_.-9".repeat(12)));
        assert!(t.valid());
    }
    #[test]
    fn a_create_without_a_target_binds_nothing_and_consumers_refuse() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(None);
        let intent = accept(&ops, &bytes, None).unwrap();
        let profile = aca::Profile::parse(&bytes).unwrap();
        assert_eq!(
            writer_code(&ops, &intent, &profile),
            "archive_target_unbound"
        );
        assert_eq!(
            for_tenant(&ops, &intent.tenant_id).unwrap_err().code,
            "archive_target_unbound"
        );
        // Old intents (no target) keep their request digest.
        let value = serde_json::to_value(&intent.payload).unwrap();
        assert!(value.get("archive_target").is_none());
    }

    #[test]
    fn a_control_projection_is_valid_only_in_its_grammar_and_isolated_from_the_archive() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        assert!(linked(1).valid());
        let edits: [fn(&mut ProjectionTarget); 8] = [
            |p| p.account = "Not-An-Account".into(),
            |p| p.container = "x".into(),
            |p| p.prefix = "../escape/".into(),
            |p| p.coordination_container = Some("control-projection".into()),
            // Sharing a container with the archive, either way round.
            |p| p.container = "sets".into(),
            |p| p.container = "coordination".into(),
            |p| p.coordination_container = Some("sets".into()),
            |p| p.coordination_container = Some("coordination".into()),
        ];
        for (at, edit) in edits.iter().enumerate() {
            let mut t = linked(1);
            edit(t.control_projection.as_deref_mut().unwrap());
            assert!(!t.valid(), "case {at}");
            let error = accept(&ops, &profile_bytes(None), Some(t)).unwrap_err();
            assert_eq!(error.code, "operation_request_invalid", "case {at}");
        }
        assert!(memory.list("").unwrap().is_empty());
        // The same container names in another account are isolated.
        let mut t = linked(1);
        t.control_projection = Some(Box::new(ProjectionTarget {
            account: "contosocontrol".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            ..projection()
        }));
        assert!(t.valid());
    }

    #[test]
    fn the_reader_consumer_rereads_the_record_bound_projection_after_a_restart() {
        let (memory, ops, intent, _) = bound();
        let (stored, _) = ops.get(&record(&ops, &intent, 1)).unwrap().unwrap();
        let value: Value = serde_json::from_slice(&stored).unwrap();
        assert_eq!(
            value["target"]["control_projection"],
            json!({
                "account": "contosoarchive",
                "container": "control-projection",
                "coordination_container": "control-coordination",
                "prefix": "tenants/contoso/",
            })
        );
        let restarted = Operations::new(memory.clone(), PREFIX);
        let archive = for_tenant(&restarted, &intent.tenant_id).unwrap();
        assert_eq!(archive.control_projection, Some(projection()));
        // The deployment's view carries exactly the same record's projection.
        assert_eq!(
            writer_secret(&restarted, DEPLOYMENT).unwrap()["control_projection"],
            value["target"]["control_projection"]
        );
        // The record's, not the archive's: distinct containers.
        assert_ne!(
            archive.control_projection.as_ref().unwrap().container,
            archive.container
        );
        // A target binding no projection serializes as before, so earlier
        // requests keep their digests.
        let unlinked = serde_json::to_value(target(1)).unwrap();
        assert!(unlinked.get("control_projection").is_none());
    }

    #[test]
    fn a_tampered_or_removed_projection_mismatches_every_consumer() {
        let (memory, ops, intent, profile) = bound();
        for edit in [
            Box::new(|v: &mut Value| {
                v["target"]["control_projection"]["container"] = json!("elsewhere")
            }) as Box<dyn FnOnce(&mut Value)>,
            Box::new(|v: &mut Value| {
                v["target"]["control_projection"]["account"] = json!("otherarchive")
            }),
            Box::new(|v: &mut Value| {
                v["target"]["control_projection"]["prefix"] = json!("tenants/other/")
            }),
            Box::new(|v: &mut Value| {
                v["target"]["control_projection"]
                    .as_object_mut()
                    .unwrap()
                    .remove("coordination_container");
            }),
            Box::new(|v: &mut Value| {
                v["target"]
                    .as_object_mut()
                    .unwrap()
                    .remove("control_projection");
            }),
        ] {
            tamper(&memory, &ops, &intent, 1, edit);
            assert_eq!(
                codes(&ops, &intent, &profile),
                ["archive_target_mismatch"; 3]
            );
        }
    }

    #[test]
    fn the_reader_consumer_requires_a_linked_create_with_a_bound_projection() {
        // Bound but naming no deployment: the writer consumer still
        // resolves; no reader does.
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(Some(WRITER_MI));
        let profile = aca::Profile::parse(&bytes).unwrap();
        let unlinked = accept(&ops, &bytes, Some(target(1))).unwrap();
        assert!(writer(&ops, &ops.load(&unlinked.operation_id).unwrap(), &profile).is_ok());
        let error = for_tenant(&ops, &unlinked.tenant_id).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "deployment_link_unbound")
        );
        // Linked but binding no projection: the writer and its secret still
        // resolve; no reader does.
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let mut t = linked(1);
        t.control_projection = None;
        let intent = accept(&ops, &bytes, Some(t)).unwrap();
        assert!(writer(&ops, &ops.load(&intent.operation_id).unwrap(), &profile).is_ok());
        // The writer's view names no projection, so no reader consumes it.
        let view = writer_secret(&ops, DEPLOYMENT).unwrap();
        assert_eq!(view.get("control_projection"), Some(&Value::Null));
        assert_eq!(view["container"], "sets");
        let error = for_tenant(&ops, &intent.tenant_id).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "archive_target_projection_unbound")
        );
    }

    pub(in crate::server::tenant_provisioning) fn reader_approval(tenant: &str) -> Approval {
        Approval {
            reader_profile: "a".repeat(64),
            scaling_rule: "b".repeat(64),
            tenant_id: tenant.into(),
            reader_app_id: APP.replace("/writer", "/reader"),
            environment_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env".into(),
            endpoint: "https://contoso-reader.internal.contoso.example".into(),
            audience: "vlite-reader-contoso".into(),
            token_secret_ref: "reader-admin-token".into(),
            key_secret_ref: None,
            delivery: BTreeMap::from([("reader-apply-g1".into(), "c".repeat(64))]),
            identity: Identity {
                resource_id: WRITER_MI.replace("contoso-writer", "contoso-reader"),
                client_id: "11111111-2222-4333-8444-555555555555".into(),
            },
        }
    }

    fn approval_request(intent: &Intent) -> ApprovalRequest {
        ApprovalRequest {
            deployment_id: DEPLOYMENT.into(),
            generation: 1,
            approval: reader_approval(&intent.tenant_id),
        }
    }

    /// A `set_readers` intent of the create's tenant naming `approval`'s
    /// digests (only its tenant and fleet are read).
    fn readers_intent(create: &Intent, approval: &Approval) -> Intent {
        Intent {
            payload: Payload::SetReaders {
                tenant_id: create.tenant_id.clone(),
                fleet: Fleet::Present {
                    min_replicas: 1,
                    max_replicas: 2,
                    reader_profile: approval.reader_profile.clone(),
                    scaling_rule: approval.scaling_rule.clone(),
                    read_routing: ReadRouting::WriterOnly,
                },
            },
            ..create.clone()
        }
    }

    fn approval_object(ops: &Operations, intent: &Intent) -> String {
        approval_name(ops, &intent.tenant_id, 1, &"a".repeat(64), &"b".repeat(64))
    }

    /// Replaces the stored approval record with `edit` of the stored one.
    fn tamper_approval(memory: &Memory, name: &str, edit: impl FnOnce(&mut Value)) {
        let mut value: Value = serde_json::from_slice(&memory.raw(name).unwrap()).unwrap();
        edit(&mut value);
        memory.delete(name).unwrap();
        memory
            .put(name, &serde_json::to_vec(&value).unwrap(), Cond::Create)
            .unwrap();
    }

    #[test]
    fn an_admin_reader_approval_is_bound_create_only_and_reread_after_a_restart() {
        let (memory, ops, intent, _) = bound();
        let request = approval_request(&intent);
        let readers = readers_intent(&intent, &request.approval);
        // Absent: the reader consumer still resolves the archive and the
        // verified create's writer apps, with no approval.
        let reader = for_reader(&ops, &readers).unwrap();
        assert_eq!(reader.approval, None);
        assert_eq!(reader.writer_apps, vec![APP.to_owned()]);
        assert_eq!(reader.archive, for_tenant(&ops, &intent.tenant_id).unwrap());

        let (view, new) = approve_readers(&ops, &request).unwrap();
        assert!(new);
        assert_eq!(
            view,
            json!({
                "deployment_id": DEPLOYMENT,
                "tenant_id": intent.tenant_id,
                "generation": 1,
                "operation_id": intent.operation_id,
                "reader_profile": "a".repeat(64),
                "scaling_rule": "b".repeat(64),
                "duplicate": false,
            })
        );
        let stored: Value =
            serde_json::from_slice(&memory.raw(&approval_object(&ops, &intent)).unwrap()).unwrap();
        assert_eq!(stored["schema"], APPROVAL_SCHEMA);
        assert_eq!(
            stored["create_request_digest"],
            intent.request_digest.as_str()
        );
        // Its own root: the archive generation listing is unaffected.
        assert_eq!(newest(&ops, &intent.tenant_id).unwrap(), Some(1));

        let restarted = Operations::new(memory.clone(), PREFIX);
        let reader = for_reader(&restarted, &readers).unwrap();
        assert_eq!(reader.approval, Some(request.approval.clone()));
        assert_eq!(reader.writer_apps, vec![APP.to_owned()]);
        // An identical retry is a duplicate; a different one conflicts.
        let (view, new) = approve_readers(&restarted, &request).unwrap();
        assert!(!new);
        assert_eq!(view["duplicate"], true);
        let mut other = approval_request(&intent);
        other.approval.endpoint = "https://elsewhere.internal.contoso.example".into();
        let error = approve_readers(&restarted, &other).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "reader_approval_conflict")
        );
        assert_eq!(
            for_reader(&restarted, &readers).unwrap().approval,
            Some(request.approval.clone())
        );
        // Another fleet's digests have no approval.
        let mut elsewhere = request.approval.clone();
        elsewhere.scaling_rule = "d".repeat(64);
        let reader = for_reader(&restarted, &readers_intent(&intent, &elsewhere)).unwrap();
        assert_eq!(reader.approval, None);
    }

    #[test]
    fn an_approval_must_name_the_linked_deployment_generation_and_tenant() {
        let (memory, ops, intent, _) = bound();
        type Edit = fn(&mut ApprovalRequest);
        let cases: [(Edit, &str); 6] = [
            (
                |r| r.deployment_id = "other-ha".into(),
                "deployment_link_unbound",
            ),
            (
                |r| r.deployment_id = "../escape".into(),
                "deployment_link_unbound",
            ),
            (|r| r.generation = 2, "reader_approval_mismatch"),
            (
                |r| r.approval.tenant_id = "fedcba9876543210fedcba9876543210".into(),
                "reader_approval_mismatch",
            ),
            (
                |r| r.approval.reader_profile = "A".repeat(64),
                "operation_request_invalid",
            ),
            (
                |r| r.approval.scaling_rule = "b".repeat(63),
                "operation_request_invalid",
            ),
        ];
        for (at, (edit, code)) in cases.iter().enumerate() {
            let mut request = approval_request(&intent);
            edit(&mut request);
            let error = approve_readers(&ops, &request).unwrap_err();
            assert_eq!(error.code, *code, "case {at}");
        }
        // Nothing was written by any refusal.
        assert!(
            memory
                .list(&format!("{PREFIX}/reader-approvals/"))
                .unwrap()
                .is_empty()
        );
        // A create linking no deployment admits no approval.
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let bytes = profile_bytes(Some(WRITER_MI));
        let unlinked = accept(&ops, &bytes, Some(target(1))).unwrap();
        let error = approve_readers(&ops, &approval_request(&unlinked)).unwrap_err();
        assert_eq!(error.code, "deployment_link_unbound");
        let readers = readers_intent(&unlinked, &reader_approval(&unlinked.tenant_id));
        assert_eq!(
            for_reader(&ops, &readers).err().unwrap().code,
            "deployment_link_unbound"
        );
    }

    #[test]
    fn a_tampered_approval_record_is_refused_by_the_reader_consumer() {
        let (memory, ops, intent, _) = bound();
        let request = approval_request(&intent);
        approve_readers(&ops, &request).unwrap();
        let readers = readers_intent(&intent, &request.approval);
        let name = approval_object(&ops, &intent);
        let original = memory.raw(&name).unwrap();
        let mismatched: [fn(&mut Value); 7] = [
            |v| v["deployment_id"] = json!("other-ha"),
            |v| v["generation"] = json!(2),
            |v| v["create_operation_id"] = json!("0".repeat(32)),
            |v| v["create_request_digest"] = json!("0".repeat(64)),
            |v| v["approval"]["tenant_id"] = json!("fedcba9876543210fedcba9876543210"),
            |v| v["approval"]["reader_profile"] = json!("e".repeat(64)),
            |v| v["approval"]["scaling_rule"] = json!("e".repeat(64)),
        ];
        for (at, edit) in mismatched.iter().enumerate() {
            tamper_approval(&memory, &name, edit);
            let error = for_reader(&ops, &readers).err().unwrap();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, "reader_approval_mismatch"),
                "case {at}"
            );
            memory.delete(&name).unwrap();
            memory.put(&name, &original, Cond::Create).unwrap();
        }
        let invalid: [fn(&mut Value); 3] = [
            |v| v["schema"] = json!("other/1"),
            |v| v["extra"] = json!(true),
            |v| v["approval"]["extra"] = json!(true),
        ];
        for (at, edit) in invalid.iter().enumerate() {
            tamper_approval(&memory, &name, edit);
            let error = for_reader(&ops, &readers).err().unwrap();
            assert_eq!(error.code, "operation_state_invalid", "case {at}");
            memory.delete(&name).unwrap();
            memory.put(&name, &original, Cond::Create).unwrap();
        }
        // Content the binding does not key on passes here; reader input
        // resolution compares every field to the resolved value.
        tamper_approval(&memory, &name, |v| {
            v["approval"]["endpoint"] = json!("https://elsewhere.internal.contoso.example")
        });
        let tampered = for_reader(&ops, &readers).unwrap().approval.unwrap();
        assert_ne!(tampered, request.approval);
        // A rebound archive record refuses before any approval is read.
        tamper(&memory, &ops, &intent, 1, |v| {
            v["target"]["account"] = json!("otherarchive")
        });
        assert_eq!(
            for_reader(&ops, &readers).err().unwrap().code,
            "archive_target_mismatch"
        );
    }

    const NIL_CLIENT: &str = "00000000-0000-0000-0000-000000000000";

    fn nil_writer_target() -> ArchiveTarget {
        let mut t = target(1);
        t.writer_identities[0].client_id = NIL_CLIENT.into();
        t
    }

    #[test]
    fn a_fresh_create_naming_a_nil_writer_client_id_is_refused_before_anything_is_retained() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let mut second = target(1);
        second.writer_identities.push(Identity {
            resource_id: WRITER_MI.replace("contoso-writer", "contoso-writer-2"),
            client_id: NIL_CLIENT.into(),
        });
        for t in [nil_writer_target(), second] {
            let error = accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(t)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "operation_request_invalid"
                )
            );
            assert!(memory.list("").unwrap().is_empty());
        }
        // Only the all-zero client ID is refused; the subscription GUID in
        // the identity's resource ID keeps its grammar.
        let mut near = target(1);
        near.writer_identities[0].client_id = "00000000-0000-0000-0000-000000000001".into();
        accept(&ops, &profile_bytes(Some(WRITER_MI)), Some(near)).unwrap();
    }

    #[test]
    fn a_historical_create_naming_a_nil_writer_client_id_still_replays_exactly() {
        let memory = Arc::new(Memory::default());
        let ops = Operations::new(memory.clone(), PREFIX);
        let profile = profile_bytes(Some(WRITER_MI));
        let payload = payload(&profile, Some(nil_writer_target()));
        let operation_id = Operations::operation_id("admin", "onboard-contoso");
        let digest = |bytes: &[u8]| hex(&Sha256::digest(bytes));
        let stored = Intent {
            schema: super::super::SCHEMA.to_owned(),
            operation_id: operation_id.clone(),
            principal: "admin".into(),
            idempotency_key_digest: digest(b"onboard-contoso"),
            request_digest: digest(&serde_json::to_vec(&payload).unwrap()),
            tenant_id: "0123456789abcdef0123456789abcdef".into(),
            payload,
            contents: {
                let mut c = vec![digest(&profile), digest(INIT)];
                c.sort();
                c
            },
            created_unix_ms: 1_600_000_000_000,
        };
        for content in [&profile[..], INIT] {
            assert!(
                ops.create(&ops.content_name(&digest(content)), content)
                    .unwrap()
            );
        }
        let name = ops.name(&operation_id, "intent.json");
        assert!(
            ops.create(&name, &serde_json::to_vec(&stored).unwrap())
                .unwrap()
        );

        let replay = accept(&ops, &profile, Some(nil_writer_target())).unwrap();
        assert_eq!(replay, stored);
        let loaded = ops.load(&operation_id).unwrap();
        assert_eq!(loaded.intent, stored);
        let parsed = aca::Profile::parse(&profile).unwrap();
        let archive = writer(&ops, &loaded, &parsed).unwrap();
        assert_eq!(archive.writer_identities[0].client_id, NIL_CLIENT);
    }

    #[test]
    fn a_fresh_reader_approval_naming_a_nil_client_id_is_refused_and_a_historical_one_replays() {
        let (memory, ops, intent, _) = bound();
        let mut request = approval_request(&intent);
        request.approval.identity.client_id = NIL_CLIENT.into();
        let error = approve_readers(&ops, &request).unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "operation_request_invalid"
            )
        );
        assert!(
            memory
                .list(&format!("{PREFIX}/reader-approvals/"))
                .unwrap()
                .is_empty()
        );

        // A record bound before the refusal existed replays exactly.
        let record = ApprovalRecord {
            schema: APPROVAL_SCHEMA.to_owned(),
            deployment_id: DEPLOYMENT.into(),
            generation: 1,
            create_operation_id: intent.operation_id.clone(),
            create_request_digest: intent.request_digest.clone(),
            approval: request.approval.clone(),
        };
        let name = approval_object(&ops, &intent);
        assert!(
            ops.create(&name, &serde_json::to_vec(&record).unwrap())
                .unwrap()
        );
        memory.hook(Op::Put, &name, || {
            panic!("historical approval replay attempted a write")
        });
        let (view, new) = approve_readers(&ops, &request).unwrap();
        assert!(!new);
        assert_eq!(view["duplicate"], true);
        let readers = readers_intent(&intent, &request.approval);
        assert_eq!(
            for_reader(&ops, &readers).unwrap().approval,
            Some(request.approval)
        );
    }
}
