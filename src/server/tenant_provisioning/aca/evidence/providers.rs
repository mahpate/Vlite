//! OD-002 read-only ARM evidence providers (option A item 1). A managed
//! identity transport can read the inventory but cannot attest its freshness.
//! Nothing here authorizes live publication.
//!
//! The observer is a dedicated user-assigned identity, separate from the
//! reader, every writer and every actuator, holding exactly one role
//! assignment visible to it: built-in Reader on the HA resource group,
//! unconditioned and undelegated. Its reads are bounded-staleness
//! observations, never a fence: an observed stopped or deleted execution,
//! replica, identity or role assignment maps only to [`NonFenceEvidence`],
//! which `ActuatorStopped::from_evidence` always refuses.
//!
//! Doc-derived and unqualified (design PRD OD-002): the
//! `Microsoft.Authorization` API version, that a `principalId` filter at
//! resource-group scope lists that principal's assignments at, above and
//! below the group, and the `nextLink` shape. Access inherited through group
//! membership, deny assignments and anything the list omits are not
//! observable here.

use super::*;
use crate::server::tenant_provisioning::{
    NonFenceEvidence, aca, arm::ManagementSubject, digest, resource_id,
};
use crate::server::unique_json::UniqueJson;
use reqwest::Url;
use serde_json::Value;

const BASE: &str = "https://management.azure.com";
/// Unqualified: taken from the published REST reference, not a live run.
const AUTHZ_API: &str = "2022-04-01";
const BODY_MAX: usize = 4 * 1024 * 1024;
const MAX_PAGES: usize = 20;
/// The built-in Reader role definition name, the same GUID in every tenant.
const READER_ROLE: &str = "acdd72a7-3385-48ef-bd42-f606fba81ae7";

/// A GET-only ARM transport authenticated as the observer.
pub(in crate::server::tenant_provisioning) trait ArmGet {
    /// The authenticated subject the transport's credential resolves to.
    fn identity(&self) -> Result<Subject, ApiError>;
    /// One GET of `url`: the HTTP status and body.
    fn get(&self, url: &Url) -> Result<(u16, Vec<u8>), ApiError>;
    /// Synthetic source freshness for offline parsing tests only.
    #[cfg(test)]
    fn attested_remaining_lease_for_test(&self) -> Option<Duration> {
        None
    }
}

/// The declared read-only observer. A declaration is not evidence:
/// [`check_grant`] proves it against an authenticated read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct Observer {
    pub(in crate::server::tenant_provisioning) identity: Identity,
    /// `/subscriptions/{guid}/resourceGroups/{group}`.
    pub(in crate::server::tenant_provisioning) resource_group: String,
    /// The longest an observation may be relied on after its read began.
    pub(in crate::server::tenant_provisioning) staleness_bound: Duration,
}

impl Observer {
    pub(in crate::server::tenant_provisioning) fn covers(&self, binding: &Binding) -> bool {
        let covered = |id| aca::isolation::in_group(&self.resource_group, id);
        self.identity.valid()
            && !self.identity.nil_client()
            && !self.staleness_bound.is_zero()
            && resource_group(&self.resource_group)
            && covered(&self.identity.resource_id)
            && matches!(
                resource_id::parse(&binding.app),
                Some((resource_id::Type::ContainerApp, _))
            )
            && covered(&binding.app)
            && binding.identity.valid()
            && !binding.identity.nil_client()
            && covered(&binding.identity.resource_id)
            && !self.identity.shares(&binding.identity)
    }

    /// Constrain even direct transport calls to the bound inventory. Only
    /// lists can carry a continuation token; never change a filter or API.
    pub(in crate::server::tenant_provisioning) fn allows(
        &self,
        binding: &Binding,
        principal: &str,
        url: &Url,
    ) -> bool {
        if url.origin().ascii_serialization() != BASE
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return false;
        }
        let path = url.path();
        let app = &binding.app;
        if path.eq_ignore_ascii_case(app) {
            return url.query() == Some(&format!("api-version={ACA_API}"));
        }
        if path.eq_ignore_ascii_case(&binding.identity.resource_id) {
            return url.query() == Some(&format!("api-version={IDENTITY_API}"));
        }
        if !list_query(url, false) {
            return false;
        }
        let Some(roles) = role_assignments(&self.resource_group, principal) else {
            return false;
        };
        if path.eq_ignore_ascii_case(roles.path()) {
            return pinned(url) == pinned(&roles);
        }
        let lower = path.to_ascii_lowercase();
        let revisions = format!("{}/revisions", app.to_ascii_lowercase());
        let replicas = lower
            .strip_prefix(&revisions)
            .and_then(|tail| tail.strip_prefix('/'))
            .and_then(|tail| tail.strip_suffix("/replicas"))
            .is_some_and(|revision| {
                safe_name(revision)
                    && revision.split_once("--").is_some_and(|(name, suffix)| {
                        !suffix.is_empty() && app.ends_with(&format!("/{name}"))
                    })
            });
        (lower == revisions || replicas) && pinned(url) == [("api-version".into(), ACA_API.into())]
    }
}

/// The observer's authenticated subject when it is separate from the reader,
/// every writer and every declared actuator, and its only visible role
/// assignment is an unconditioned, undelegated built-in Reader on exactly
/// its resource group. Anything else, including an empty actuator list or
/// any failed, partial or malformed read, refuses `reader_evidence_unproven`.
pub(in crate::server::tenant_provisioning) fn check_grant(
    observer: &Observer,
    arm: &dyn ArmGet,
    binding: &Binding,
    actuators: &[Identity],
) -> Result<Subject, ApiError> {
    let separate =
        |other: &Identity| other.valid() && !other.nil_client() && !observer.identity.shares(other);
    if !observer.covers(binding)
        || actuators.is_empty()
        || !binding.archive.writer_identities.iter().all(separate)
        || !actuators.iter().all(separate)
    {
        return Err(unproven());
    }
    let subject = arm.identity().map_err(|_| unproven())?;
    if !same_identity(&subject.identity, &observer.identity)
        || !guid(&subject.directory_tenant)
        || !guid(&subject.principal)
    {
        return Err(unproven());
    }
    let url =
        role_assignments(&observer.resource_group, &subject.principal).ok_or_else(unproven)?;
    match list(arm, url)?.as_slice() {
        [only] if reader_grant(only, &observer.resource_group, &subject.principal) => Ok(subject),
        _ => Err(unproven()),
    }
}

/// What an observer read may report about a former actuator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) enum ActuatorObservation {
    ExecutionStopped,
    ExecutionDeleted,
    ReplicaDeleted,
    IdentityDeleted,
    RoleAssignmentAbsent,
    /// Nothing changed for this long.
    Unchanged(Duration),
}

impl ActuatorObservation {
    /// The only form an observation takes toward a takeover: evidence that
    /// never fences a former actuator.
    pub(in crate::server::tenant_provisioning) fn non_fence(self) -> NonFenceEvidence {
        match self {
            Self::ExecutionStopped => NonFenceEvidence::StoppedStatus,
            Self::ExecutionDeleted => NonFenceEvidence::ExecutionDeleted,
            Self::ReplicaDeleted => NonFenceEvidence::PodDeleted,
            Self::IdentityDeleted => NonFenceEvidence::IdentityDeleted,
            Self::RoleAssignmentAbsent => NonFenceEvidence::RoleDeleted,
            Self::Unchanged(age) => NonFenceEvidence::Elapsed(age),
        }
    }
}

/// `/subscriptions/{guid}/resourceGroups/{group}` in `resource_id::parse`'s
/// grammar, fixed segments in any letter case.
fn resource_group(id: &str) -> bool {
    let segments: Vec<&str> = id.split('/').collect();
    id.len() <= 512
        && matches!(
            segments.as_slice(),
            ["", subscriptions, subscription, groups, group]
                if subscriptions.eq_ignore_ascii_case("subscriptions")
                    && groups.eq_ignore_ascii_case("resourceGroups")
                    && resource_id::parse(&format!(
                        "/subscriptions/{subscription}/resourceGroups/{group}/providers/Microsoft.App/managedEnvironments/scope"
                    ))
                    .is_some()
        )
}

/// The role assignments of `principal` visible at `group`; both are
/// validated before this, so neither can escape the path or the filter.
fn role_assignments(group: &str, principal: &str) -> Option<Url> {
    Url::parse(&format!(
        "{BASE}{group}/providers/Microsoft.Authorization/roleAssignments?api-version={AUTHZ_API}&$filter=principalId%20eq%20'{principal}'"
    ))
    .ok()
}

fn reader_grant(item: &Value, group: &str, principal: &str) -> bool {
    let Some(subscription) = group.split('/').nth(2) else {
        return false;
    };
    let reader = format!(
        "/subscriptions/{subscription}/providers/Microsoft.Authorization/roleDefinitions/{READER_ROLE}"
    );
    let field = |name: &str| aca::at(item, &["properties", name]);
    let text = |name: &str| field(name).ok().flatten().and_then(Value::as_str);
    let absent = |name: &str| matches!(field(name), Ok(None | Some(Value::Null)));
    text("roleDefinitionId").is_some_and(|role| role.eq_ignore_ascii_case(&reader))
        && text("scope").is_some_and(|scope| scope.eq_ignore_ascii_case(group))
        && text("principalId") == Some(principal)
        && text("principalType") == Some("ServicePrincipal")
        && absent("condition")
        && absent("conditionVersion")
        && absent("delegatedManagedIdentityResourceId")
}

/// Every item of a paged ARM list. Each page must be a 200 with a
/// duplicate-free JSON body holding a `value` array; a `nextLink` is absent,
/// null or empty (the end), or a URL under the base, on the same path, with
/// the same `api-version` and `$filter` parameters (once each, as sent).
/// Other parameters, such as a skip token, are the provider's own. More than
/// [`MAX_PAGES`] pages, or any other shape, refuses.
fn list(arm: &dyn ArmGet, first: Url) -> Result<Vec<Value>, ApiError> {
    let path = first.path().to_owned();
    let expected = pinned(&first);
    let mut items = Vec::new();
    let mut next = Some(first);
    for _ in 0..MAX_PAGES {
        let Some(url) = next.take() else {
            break;
        };
        let (status, body) = arm.get(&url).map_err(|_| unproven())?;
        if status != 200 || body.len() > BODY_MAX {
            return Err(unproven());
        }
        let UniqueJson(page) = serde_json::from_slice(&body).map_err(|_| unproven())?;
        let value = aca::at(&page, &["value"])
            .map_err(|_| unproven())?
            .and_then(Value::as_array)
            .ok_or_else(unproven)?;
        items.extend(value.iter().cloned());
        next = match aca::at(&page, &["nextLink"]).map_err(|_| unproven())? {
            None | Some(Value::Null) => None,
            Some(Value::String(link)) if link.is_empty() => None,
            Some(Value::String(link)) => {
                Some(continuation(link, &path, &expected).ok_or_else(unproven)?)
            }
            Some(_) => return Err(unproven()),
        };
    }
    if next.is_some() {
        return Err(unproven());
    }
    Ok(items)
}

fn continuation(link: &str, path: &str, expected: &[(String, String)]) -> Option<Url> {
    let url = Url::parse(link).ok()?;
    let base = Url::parse(BASE).ok()?;
    let under = url.scheme() == base.scheme()
        && url.host_str() == base.host_str()
        && url.port_or_known_default() == base.port_or_known_default()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none();
    (under
        && url.path().eq_ignore_ascii_case(path)
        && list_query(&url, true)
        && pinned(&url) == expected)
        .then_some(url)
}

/// Accept one opaque cursor across both spellings. An alias must not
/// select a different page from the one the observer validated.
fn list_query(url: &Url, require_cursor: bool) -> bool {
    let mut cursor = false;
    for (key, value) in url.query_pairs() {
        if key.eq_ignore_ascii_case("api-version") || key.eq_ignore_ascii_case("$filter") {
            continue;
        }
        if cursor
            || value.trim().is_empty()
            || !(key.eq_ignore_ascii_case("$skiptoken") || key.eq_ignore_ascii_case("skiptoken"))
        {
            return false;
        }
        cursor = true;
    }
    cursor || !require_cursor
}

/// The `api-version` and `$filter` parameters, keys lowercased, sorted.
fn pinned(url: &Url) -> Vec<(String, String)> {
    let mut pairs: Vec<_> = url
        .query_pairs()
        .filter(|(key, _)| {
            key.eq_ignore_ascii_case("api-version") || key.eq_ignore_ascii_case("$filter")
        })
        .map(|(key, value)| (key.to_ascii_lowercase(), value.into_owned()))
        .collect();
    pairs.sort();
    pairs
}

/// Unqualified: the Container Apps API version the ARM adapter pins.
const ACA_API: &str = "2026-07-01";
/// Unqualified: taken from the published REST reference, not a live run.
const IDENTITY_API: &str = "2023-01-31";
const NAME_MAX: usize = 128;
const REVISION_TYPE: &str = "Microsoft.App/containerApps/revisions";

/// The reader app's platform inventory read by the observer (option A item
/// 1b): the app, its reader identity's directory mapping, every listed
/// revision and its replicas, including claimed empty lists. A bounded-staleness
/// observation, never a fence and never filled from `desired`: a field the
/// read does not show exactly refuses `reader_evidence_unproven`. The current
/// transport cannot attest source freshness, so non-test fleet reads refuse.
///
/// Doc-derived and unqualified (design PRD OD-002): the replica list path
/// and shape, the managed-identity resource API version and its
/// `tenantId`/`principalId`/`clientId` shape, and the app `etag` (else
/// `systemData.lastModifiedAt`) as the app version.
pub(in crate::server::tenant_provisioning) struct ArmFleet<'a> {
    pub(in crate::server::tenant_provisioning) observer: Observer,
    pub(in crate::server::tenant_provisioning) arm: &'a dyn ArmGet,
    pub(in crate::server::tenant_provisioning) actuators: Vec<Identity>,
    /// The reader app body the binding's `config_digest` names.
    pub(in crate::server::tenant_provisioning) desired: Value,
}

impl sealed::Source for ArmFleet<'_> {}

impl FleetReadSource for ArmFleet<'_> {
    fn read_fleet(&self, request: &Request) -> Result<Read<PlatformFleet>, ApiError> {
        let started = monotonic().ok_or_else(unproven)?;
        #[cfg(not(test))]
        let attested_lease: Option<Duration> = None;
        #[cfg(test)]
        let attested_lease = self.arm.attested_remaining_lease_for_test();
        let attested_lease = attested_lease.ok_or_else(unproven)?;
        let binding = &request.binding;
        let (value, version) = self.inspect(binding)?;
        let bound = self
            .observer
            .staleness_bound
            .min(Duration::from_millis(binding.staleness_bound_ms));
        let elapsed = monotonic()
            .and_then(|now| now.checked_sub(started))
            .ok_or_else(unproven)?;
        let remaining_lease = attested_lease
            .min(bound)
            .checked_sub(elapsed)
            .filter(|left| !left.is_zero())
            .ok_or_else(unproven)?;
        Ok(Read {
            request: request.clone(),
            completeness: Completeness::Complete,
            version,
            remaining_lease,
            value,
        })
    }
}

impl ArmFleet<'_> {
    /// Diagnostic inventory only. Neither this nor a successful GET yields
    /// the leased receipt required by `collect_fleet`.
    pub(in crate::server::tenant_provisioning) fn inspect(
        &self,
        binding: &Binding,
    ) -> Result<(PlatformFleet, String), ApiError> {
        let observer = check_grant(&self.observer, self.arm, binding, &self.actuators)?;
        let desired = &self.desired;
        let delivery = aca::reader_delivery(desired)
            .ok()
            .flatten()
            .ok_or_else(unproven)?;
        let Some((resource_id::Type::ContainerApp, name)) = resource_id::parse(&binding.app) else {
            return Err(unproven());
        };
        if !binding.identity.valid()
            || digest::config_digest(desired) != binding.config_digest
            || delivery.generation != binding.delivery_generation
        {
            return Err(unproven());
        }
        let app = object(self.arm, &binding.app, ACA_API)?;
        let config_digest = digest::observed_digest(desired, &app);
        if config_digest != binding.config_digest
            || aca::storage_drift(Some(desired), &app)
            || aca::identity_drift(Some(desired), &app)
            || aca::secret_drift(Some(desired), &app)
        {
            return Err(unproven());
        }
        let version = app_version(&app).ok_or_else(unproven)?;
        let subject = self.reader(binding, &app)?;
        if subject.directory_tenant != observer.directory_tenant
            || subject.principal == observer.principal
        {
            return Err(unproven());
        }
        let revisions = self.revisions(&binding.app, name, desired, &app)?;
        let mut replicas = Vec::new();
        let mut instances = BTreeMap::new();
        let mut containers = BTreeSet::new();
        for (revision, count) in &revisions {
            let listed = self.replicas(&binding.app, &revision.name)?;
            if u64::try_from(listed.len()).ok() != Some(*count) {
                return Err(unproven());
            }
            for replica in listed {
                replicas.push((replica.name.clone(), revision.name.clone()));
                if !containers.insert(replica.container_id.clone())
                    || instances
                        .insert(replica.name.to_ascii_lowercase(), replica)
                        .is_some()
                {
                    return Err(unproven());
                }
            }
        }
        // A restart need not change either the app ETag or the replica name.
        let version =
            sha256_hex(&serde_json::to_vec(&(version, instances)).map_err(|_| unproven())?);
        let fleet = PlatformFleet {
            target_generation: binding.target_generation,
            subject,
            app: binding.app.clone(),
            config_digest,
            delivery_generation: delivery.generation,
            revisions: revisions
                .into_iter()
                .map(|(revision, _)| revision)
                .collect(),
            replicas,
        };
        Ok((fleet, version))
    }

    /// The reader identity's authenticated directory mapping: the app's one
    /// user-assigned identity is the bound one, and the identity resource's
    /// own read agrees with the app's echo.
    fn reader(&self, binding: &Binding, app: &Value) -> Result<Subject, ApiError> {
        let want = &binding.identity;
        let assigned = aca::at(app, &["identity", "userAssignedIdentities"])
            .map_err(|_| unproven())?
            .and_then(Value::as_object)
            .ok_or_else(unproven)?;
        let mut entries = assigned.iter();
        let (Some((id, echo)), None) = (entries.next(), entries.next()) else {
            return Err(unproven());
        };
        let text = |key| aca::at(echo, &[key]).ok().flatten().and_then(Value::as_str);
        let echoed = text("principalId")
            .filter(|p| guid(p))
            .ok_or_else(unproven)?;
        if !id.eq_ignore_ascii_case(&want.resource_id)
            || text("clientId") != Some(want.client_id.as_str())
        {
            return Err(unproven());
        }
        let found = object(self.arm, &want.resource_id, IDENTITY_API)?;
        let mapping = ManagementSubject::mapped(&found, want).ok_or_else(unproven)?;
        if mapping.object != echoed {
            return Err(unproven());
        }
        Ok(Subject {
            identity: want.clone(),
            directory_tenant: mapping.directory,
            principal: mapping.object,
        })
    }

    /// Every listed revision of `app`, mirroring the ARM adapter's revision
    /// grammar; any malformed, foreign or duplicate item refuses.
    fn revisions(
        &self,
        app: &str,
        name: &str,
        desired: &Value,
        found: &Value,
    ) -> Result<Vec<(Revision, u64)>, ApiError> {
        let url = Url::parse(&format!("{BASE}{app}/revisions?api-version={ACA_API}"))
            .map_err(|_| unproven())?;
        let prefix = format!("{name}--");
        let mut seen = BTreeSet::new();
        let mut revisions = Vec::new();
        for item in list(self.arm, url)? {
            let revision = revision(&item, app, &prefix, desired, found).ok_or_else(unproven)?;
            if !seen.insert(revision.0.name.to_ascii_lowercase()) {
                return Err(unproven());
            }
            revisions.push(revision);
        }
        Ok(revisions)
    }

    fn replicas(&self, app: &str, revision: &str) -> Result<Vec<RunningReplica>, ApiError> {
        let path = format!("{app}/revisions/{revision}/replicas");
        let url =
            Url::parse(&format!("{BASE}{path}?api-version={ACA_API}")).map_err(|_| unproven())?;
        list(self.arm, url)?
            .iter()
            .map(|item| RunningReplica::read(item, &path, &self.desired).ok_or_else(unproven))
            .collect()
    }
}

/// Correlate repeated reads of the same ACA container, never a lease or stop proof.
#[derive(PartialEq, Eq, serde::Serialize)]
pub(in crate::server::tenant_provisioning) struct RunningReplica {
    pub(in crate::server::tenant_provisioning) name: String,
    container_id: String,
    restarts: u64,
}

impl RunningReplica {
    pub(in crate::server::tenant_provisioning) fn read(
        item: &Value,
        path: &str,
        desired: &Value,
    ) -> Option<Self> {
        let name = aca::at(item, &["name"]).ok()??.as_str()?;
        let id = aca::at(item, &["id"]).ok()??.as_str()?;
        let kind = aca::at(item, &["type"]).ok()??.as_str()?;
        let properties = aca::at(item, &["properties"]).ok()??;
        match aca::at(properties, &["initContainers"]).ok()? {
            None | Some(Value::Null) => {}
            Some(Value::Array(init)) if init.is_empty() => {}
            _ => return None,
        }
        let [container] = aca::at(properties, &["containers"])
            .ok()??
            .as_array()?
            .as_slice()
        else {
            return None;
        };
        let [expected] = desired
            .pointer("/properties/template/containers")?
            .as_array()?
            .as_slice()
        else {
            return None;
        };
        let container_id = aca::at(container, &["containerId"]).ok()??.as_str()?;
        if !safe_name(name)
            || !id.eq_ignore_ascii_case(&format!("{path}/{name}"))
            || !kind.eq_ignore_ascii_case("Microsoft.App/containerApps/revisions/replicas")
            || aca::at(properties, &["runningState"]).ok()?? != "Running"
            || aca::at(container, &["name"]).ok()?? != expected.get("name")?.as_str()?
            || aca::at(container, &["runningState"]).ok()?? != "Running"
            || aca::at(container, &["started"]).ok()?? != true
            || aca::at(container, &["ready"]).ok()?? != true
            || !text(container_id)
            || container_id.chars().any(char::is_whitespace)
        {
            return None;
        }
        Some(Self {
            name: name.to_owned(),
            container_id: container_id.to_owned(),
            restarts: aca::at(container, &["restartCount"]).ok()??.as_u64()?,
        })
    }

    #[cfg(test)]
    pub(in crate::server::tenant_provisioning) fn sample(
        path: &str,
        name: &str,
        container: &str,
    ) -> Value {
        serde_json::json!({
            "id": format!("{path}/{name}"), "name": name,
            "type":"Microsoft.App/containerApps/revisions/replicas",
            "properties": {"runningState":"Running","containers":[{
                "name":container, "runningState":"Running", "started":true, "ready":true,
                "containerId":format!("containerd://{name}"), "restartCount":0
            }]}
        })
    }
}

/// One GET of the resource `id`: a 200 with a duplicate-free JSON object
/// whose `id` is `id`.
fn object(arm: &dyn ArmGet, id: &str, api: &str) -> Result<Value, ApiError> {
    let url = Url::parse(&format!("{BASE}{id}?api-version={api}")).map_err(|_| unproven())?;
    if url.path() != id || url.query() != Some(&format!("api-version={api}")) {
        return Err(unproven());
    }
    let (status, body) = arm.get(&url).map_err(|_| unproven())?;
    if status != 200 || body.len() > BODY_MAX {
        return Err(unproven());
    }
    let UniqueJson(found) = serde_json::from_slice(&body).map_err(|_| unproven())?;
    let echoed = aca::at(&found, &["id"])
        .ok()
        .flatten()
        .and_then(Value::as_str);
    if !found.is_object() || !echoed.is_some_and(|echoed| echoed.eq_ignore_ascii_case(id)) {
        return Err(unproven());
    }
    Ok(found)
}

/// A present `etag` must be a nonblank string; only an absent `etag` allows
/// the RFC 3339 `systemData.lastModifiedAt` fallback. Neither proves freshness.
fn app_version(app: &Value) -> Option<String> {
    match aca::at(app, &["etag"]).ok()? {
        Some(value) => value
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned),
        None => aca::at(app, &["systemData", "lastModifiedAt"])
            .ok()??
            .as_str()
            .filter(|s| rfc3339(s))
            .map(str::to_owned),
    }
}

fn rfc3339(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return false;
    }
    let number = |digits: &[u8]| {
        digits.iter().try_fold(0_u32, |n, digit| {
            digit
                .is_ascii_digit()
                .then(|| n * 10 + u32::from(digit - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second)) = (
        number(&bytes[..4]),
        number(&bytes[5..7]),
        number(&bytes[8..10]),
        number(&bytes[11..13]),
        number(&bytes[14..16]),
        number(&bytes[17..19]),
    ) else {
        return false;
    };
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => return false,
    };
    if day == 0 || day > days || hour > 23 || minute > 59 || second > 60 {
        return false;
    }
    let mut end = 19;
    if bytes[end] == b'.' {
        end += 1;
        let start = end;
        while bytes.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == start {
            return false;
        }
    }
    match &bytes[end..] {
        [b'Z' | b'z'] => true,
        [b'+' | b'-', h1, h2, b':', m1, m2] => {
            number(&[*h1, *h2]).is_some_and(|h| h <= 23)
                && number(&[*m1, *m2]).is_some_and(|m| m <= 59)
        }
        _ => false,
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// The ARM adapter's revision grammar: a name `{app}--{suffix}`, an `id`
/// `{app id}/revisions/{name}`, a `type` [`REVISION_TYPE`], a boolean
/// `active`, a JSON integer replica count within u64 and an
/// object template. A deactivated revision with draining replicas cannot
/// prove either reader eligibility or a completed drain.
fn revision(
    item: &Value,
    id: &str,
    prefix: &str,
    desired: &Value,
    found: &Value,
) -> Option<(Revision, u64)> {
    let name = aca::at(item, &["name"]).ok()??.as_str()?;
    let own = name.len() > prefix.len()
        && name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
    if !own || !safe_name(name) {
        return None;
    }
    match aca::at(item, &["id"]).ok()? {
        Some(Value::String(listed))
            if listed.eq_ignore_ascii_case(&format!("{id}/revisions/{name}")) => {}
        _ => return None,
    }
    match aca::at(item, &["type"]).ok()? {
        Some(Value::String(listed)) if listed.eq_ignore_ascii_case(REVISION_TYPE) => {}
        _ => return None,
    }
    let properties = aca::at(item, &["properties"]).ok()??;
    let flagged = aca::at(properties, &["active"]).ok()??.as_bool()?;
    let replicas = aca::at(properties, &["replicas"]).ok()??.as_u64()?;
    if !flagged && replicas != 0 {
        return None;
    }
    let template = aca::at(properties, &["template"])
        .ok()?
        .filter(|t| t.is_object())?;
    if aca::storage_drift(Some(desired), item) {
        return None;
    }
    let mut shadow = found.clone();
    shadow
        .as_object_mut()?
        .entry("properties")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()?
        .insert("template".into(), template.clone());
    Some((
        Revision {
            name: name.into(),
            active: flagged,
            config_digest: digest::observed_digest(desired, &shadow),
        },
        replicas,
    ))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{
        Permissions, ServingReads, access, binding, recorded, serving, subject,
    };
    use super::*;
    use crate::server::tenant_provisioning::{ActuatorStopped, Fence};
    use serde_json::json;
    use std::cell::RefCell;

    const SUB: &str = "00000000-0000-0000-0000-000000000000";
    const GROUP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1";
    const OBSERVER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-observer";
    const ACTUATOR: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-actuator";
    const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-writer";
    const PRINCIPAL: &str = "eeeeeeee-1111-2222-3333-ffffffffffff";
    const CONTRIBUTOR: &str = "b24988ac-6180-42a0-ab88-20f7382dd24c";

    struct Recorded {
        subject: Option<Subject>,
        pages: Vec<(String, u16, Vec<u8>)>,
        seen: RefCell<Vec<String>>,
        attested_lease: Option<Duration>,
        identity_delay: Duration,
    }

    impl ArmGet for Recorded {
        fn attested_remaining_lease_for_test(&self) -> Option<Duration> {
            self.attested_lease
        }

        fn identity(&self) -> Result<Subject, ApiError> {
            advance_clock_by_for_test(self.identity_delay);
            self.subject
                .clone()
                .ok_or_else(|| conflict("token_unavailable", "no observer token"))
        }

        fn get(&self, url: &Url) -> Result<(u16, Vec<u8>), ApiError> {
            self.seen.borrow_mut().push(url.to_string());
            self.pages
                .iter()
                .find(|(recorded, ..)| recorded == url.as_str())
                .map(|(_, status, body)| (*status, body.clone()))
                .ok_or_else(|| conflict("unreachable", "no recording"))
        }
    }

    fn identity(resource_id: &str, client_id: &str) -> Identity {
        Identity {
            resource_id: resource_id.into(),
            client_id: client_id.into(),
        }
    }

    fn observer() -> Observer {
        Observer {
            identity: identity(OBSERVER, "22222222-3333-4444-8555-666666666666"),
            resource_group: GROUP.into(),
            staleness_bound: Duration::from_secs(30),
        }
    }

    fn actuators() -> Vec<Identity> {
        vec![identity(ACTUATOR, "33333333-4444-4555-8666-777777777777")]
    }

    fn observed() -> Subject {
        Subject {
            identity: observer().identity,
            directory_tenant: subject().directory_tenant,
            principal: PRINCIPAL.into(),
        }
    }

    fn first() -> String {
        role_assignments(GROUP, PRINCIPAL).unwrap().to_string()
    }

    fn link(extra: &str) -> String {
        format!(
            "{BASE}{GROUP}/providers/Microsoft.Authorization/roleAssignments?$filter=principalId%20eq%20'{PRINCIPAL}'&api-version={AUTHZ_API}{extra}"
        )
    }

    fn key(url: &str) -> String {
        Url::parse(url).unwrap().to_string()
    }

    fn grant(scope: &str, role: &str) -> Value {
        json!({
            "id": format!("{scope}/providers/Microsoft.Authorization/roleAssignments/12345678-1234-4234-8234-123456789012"),
            "type": "Microsoft.Authorization/roleAssignments",
            "properties": {
                "roleDefinitionId": format!("/subscriptions/{SUB}/providers/Microsoft.Authorization/roleDefinitions/{role}"),
                "principalId": PRINCIPAL,
                "principalType": "ServicePrincipal",
                "scope": scope,
                "condition": null,
                "conditionVersion": null,
                "delegatedManagedIdentityResourceId": null
            }
        })
    }

    fn page(items: Vec<Value>, next: Option<Value>) -> Vec<u8> {
        let mut page = json!({ "value": items });
        if let Some(next) = next {
            page["nextLink"] = next;
        }
        serde_json::to_vec(&page).unwrap()
    }

    fn arm(pages: Vec<(String, u16, Vec<u8>)>) -> Recorded {
        Recorded {
            subject: Some(observed()),
            pages,
            seen: RefCell::new(Vec::new()),
            attested_lease: None,
            identity_delay: Duration::ZERO,
        }
    }

    fn reader_only() -> Recorded {
        arm(vec![(
            first(),
            200,
            page(vec![grant(GROUP, READER_ROLE)], None),
        )])
    }

    fn check(arm: &Recorded) -> Result<Subject, ApiError> {
        check_grant(&observer(), arm, &binding(), &actuators())
    }

    #[track_caller]
    fn refused(result: Result<Subject, ApiError>) {
        assert_eq!(result.err().unwrap().code, "reader_evidence_unproven");
    }

    #[test]
    fn a_sole_reader_grant_on_the_group_is_accepted() {
        let recorded = reader_only();
        assert_eq!(check(&recorded).unwrap(), observed());
        let seen = recorded.seen.borrow();
        assert_eq!(*seen, vec![first()]);
        assert!(seen[0].starts_with(&format!("{BASE}{GROUP}/providers/")));
    }

    #[test]
    fn a_continued_list_is_read_to_its_end() {
        let next = link("&$skiptoken=page-2");
        let recorded = arm(vec![
            (first(), 200, page(vec![], Some(json!(next)))),
            (
                key(&next),
                200,
                page(vec![grant(GROUP, READER_ROLE)], Some(json!(""))),
            ),
        ]);
        assert_eq!(check(&recorded).unwrap(), observed());
        assert_eq!(recorded.seen.borrow().len(), 2);
    }

    #[test]
    fn an_unauthenticated_or_mismatched_observer_refuses() {
        let mut recorded = reader_only();
        recorded.subject = None;
        refused(check(&recorded));
        assert!(recorded.seen.borrow().is_empty());

        for change in [
            |s: &mut Subject| s.identity.client_id = "44444444-5555-4666-8777-888888888888".into(),
            |s: &mut Subject| s.identity.resource_id = ACTUATOR.into(),
            |s: &mut Subject| s.principal = PRINCIPAL.to_ascii_uppercase(),
            |s: &mut Subject| s.directory_tenant = "not-a-tenant".into(),
            |s: &mut Subject| s.directory_tenant = SUB.into(),
            |s: &mut Subject| s.principal = SUB.into(),
        ] {
            let mut recorded = reader_only();
            change(recorded.subject.as_mut().unwrap());
            refused(check(&recorded));
            assert!(recorded.seen.borrow().is_empty());
        }
    }

    #[test]
    fn an_observer_not_separate_from_reader_writer_or_actuator_refuses() {
        let recorded = reader_only();
        let reader = binding().identity;
        let mut shared = binding();
        shared.archive.writer_identities = vec![identity(WRITER, &observer().identity.client_id)];
        refused(check_grant(&observer(), &recorded, &shared, &actuators()));
        for observer in [
            Observer {
                identity: reader.clone(),
                ..observer()
            },
            Observer {
                identity: identity(OBSERVER, &reader.client_id),
                ..observer()
            },
            Observer {
                identity: identity(
                    &ACTUATOR.to_ascii_uppercase(),
                    "55555555-6666-4777-8888-999999999999",
                ),
                ..observer()
            },
        ] {
            refused(check_grant(&observer, &recorded, &binding(), &actuators()));
        }
        refused(check_grant(&observer(), &recorded, &binding(), &[]));
        refused(check_grant(
            &observer(),
            &recorded,
            &binding(),
            &[identity(
                "not-an-identity",
                "33333333-4444-4555-8666-777777777777",
            )],
        ));
        assert!(recorded.seen.borrow().is_empty());
    }

    #[test]
    fn a_malformed_observer_declaration_refuses() {
        let recorded = reader_only();
        for group in [
            "",
            "/subscriptions/00000000-0000-0000-0000-000000000000",
            "/subscriptions/not-a-guid/resourceGroups/rg-1",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/app",
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg?x=1",
            "subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1",
        ] {
            let observer = Observer {
                resource_group: group.into(),
                ..observer()
            };
            refused(check_grant(&observer, &recorded, &binding(), &actuators()));
        }
        let zero = Observer {
            staleness_bound: Duration::ZERO,
            ..observer()
        };
        refused(check_grant(&zero, &recorded, &binding(), &actuators()));
        let foreign = Observer {
            identity: identity(APP_ID, "22222222-3333-4444-8555-666666666666"),
            ..observer()
        };
        refused(check_grant(&foreign, &recorded, &binding(), &actuators()));
        assert!(recorded.seen.borrow().is_empty());
    }

    const APP_ID: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/contoso-observer";

    #[test]
    fn the_observers_grant_must_cover_the_bound_app_and_both_identities() {
        let reads = reader_only();
        for edit in [
            |b: &mut Binding| b.app = b.app.replace("/rg-1/", "/rg-10/"),
            |b: &mut Binding| {
                b.identity.resource_id = b.identity.resource_id.replace("/rg-1/", "/rg-10/");
            },
            |b: &mut Binding| b.identity.client_id = SUB.into(),
        ] {
            let mut other = binding();
            edit(&mut other);
            refused(check_grant(&observer(), &reads, &other, &actuators()));
        }
        let mut other = observer();
        other.identity.resource_id = OBSERVER.replace("/rg-1/", "/rg-10/");
        let mut foreign = reader_only();
        foreign.subject.as_mut().unwrap().identity = other.identity.clone();
        refused(check_grant(&other, &foreign, &binding(), &actuators()));
        assert!(reads.seen.borrow().is_empty() && foreign.seen.borrow().is_empty());
    }

    #[test]
    fn any_grant_other_than_a_sole_unconditioned_group_reader_refuses() {
        let mut conditioned = grant(GROUP, READER_ROLE);
        conditioned["properties"]["condition"] = json!("@Resource[x] == 'y'");
        let mut delegated = grant(GROUP, READER_ROLE);
        delegated["properties"]["delegatedManagedIdentityResourceId"] = json!(OBSERVER);
        let mut other_principal = grant(GROUP, READER_ROLE);
        other_principal["properties"]["principalId"] = json!(subject().principal);
        let mut untyped = grant(GROUP, READER_ROLE);
        untyped["properties"]["scope"] = json!(7);
        let mut ambiguous = grant(GROUP, READER_ROLE);
        ambiguous["properties"]["Condition"] = json!("unexpected");
        let mut user = grant(GROUP, READER_ROLE);
        user["properties"]["principalType"] = json!("User");
        let resource = format!("{GROUP}/providers/Microsoft.App/containerApps/contoso-reader");
        for items in [
            vec![],
            vec![grant(GROUP, CONTRIBUTOR)],
            vec![grant(&format!("/subscriptions/{SUB}"), READER_ROLE)],
            vec![grant(
                &format!("/subscriptions/{SUB}/resourceGroups/rg-2"),
                READER_ROLE,
            )],
            vec![grant(&resource, READER_ROLE)],
            vec![grant(GROUP, READER_ROLE), grant(GROUP, READER_ROLE)],
            vec![
                grant(GROUP, READER_ROLE),
                grant(&format!("/subscriptions/{SUB}"), CONTRIBUTOR),
            ],
            vec![conditioned],
            vec![delegated],
            vec![other_principal],
            vec![untyped],
            vec![ambiguous],
            vec![user],
            vec![json!({ "id": "x" })],
        ] {
            refused(check(&arm(vec![(first(), 200, page(items, None))])));
        }
    }

    #[test]
    fn a_differently_cased_continuation_cannot_truncate_observer_access() {
        let body = json!({
            "value": [grant(GROUP, READER_ROLE)],
            "NextLink": link("&$skiptoken=page-2")
        });
        refused(check(&arm(vec![(
            first(),
            200,
            serde_json::to_vec(&body).unwrap(),
        )])));
    }

    #[test]
    fn a_failed_or_malformed_read_refuses() {
        let body = page(vec![grant(GROUP, READER_ROLE)], None);
        for (status, body) in [
            (403, body.clone()),
            (429, body.clone()),
            (500, body.clone()),
            (200, br#"{"value": [], "value": []}"#.to_vec()),
            (200, br#"{"items": []}"#.to_vec()),
            (200, br#"{"value": {}}"#.to_vec()),
            (200, b"not json".to_vec()),
            (200, vec![b' '; BODY_MAX + 1]),
        ] {
            refused(check(&arm(vec![(first(), status, body)])));
        }
        refused(check(&arm(vec![])));
    }

    #[test]
    fn an_unbound_next_link_refuses() {
        let reader = || page(vec![grant(GROUP, READER_ROLE)], None);
        let foreign = format!(
            "https://example.com{GROUP}/providers/Microsoft.Authorization/roleAssignments?$filter=principalId%20eq%20'{PRINCIPAL}'&api-version={AUTHZ_API}"
        );
        let other_path = format!(
            "{BASE}/subscriptions/{SUB}/providers/Microsoft.Authorization/roleAssignments?$filter=principalId%20eq%20'{PRINCIPAL}'&api-version={AUTHZ_API}"
        );
        let no_version = format!(
            "{BASE}{GROUP}/providers/Microsoft.Authorization/roleAssignments?$filter=principalId%20eq%20'{PRINCIPAL}'"
        );
        let no_filter = format!(
            "{BASE}{GROUP}/providers/Microsoft.Authorization/roleAssignments?api-version={AUTHZ_API}"
        );
        let other_filter = format!(
            "{BASE}{GROUP}/providers/Microsoft.Authorization/roleAssignments?$filter=atScope()&api-version={AUTHZ_API}"
        );
        let links = [
            json!(7),
            json!({ "href": link("") }),
            json!("not a url"),
            json!(foreign),
            json!(link("").replace("https://", "http://")),
            json!(link("").replace("https://", "https://user:pass@")),
            json!(link("#fragment")),
            json!(other_path),
            json!(no_version),
            json!(no_filter),
            json!(other_filter),
            json!(link("&api-version=2018-01-01-preview")),
            json!(link("&$filter=atScope()")),
            json!(link("&$skiptoken=a&skipToken=b")),
            json!(link("&$skiptoken=a&%24skiptoken=b")),
            json!(link("&$skiptoken=")),
            json!(link("&$top=1")),
            json!(link("")),
            json!(link("").replace(AUTHZ_API, "2015-07-01")),
        ];
        for next in links {
            let target = next.as_str().and_then(|l| Url::parse(l).ok());
            let mut pages = vec![(first(), 200, page(vec![], Some(next)))];
            if let Some(target) = target {
                pages.push((target.to_string(), 200, reader()));
            }
            refused(check(&arm(pages)));
        }
    }

    #[test]
    fn more_than_the_page_limit_refuses() {
        let mut pages = vec![(
            first(),
            200,
            page(vec![], Some(json!(link("&$skiptoken=1")))),
        )];
        for n in 1..=MAX_PAGES {
            let next = link(&format!("&$skiptoken={}", n + 1));
            pages.push((
                key(&link(&format!("&$skiptoken={n}"))),
                200,
                page(vec![], Some(json!(next))),
            ));
        }
        let recorded = arm(pages);
        refused(check(&recorded));
        assert_eq!(recorded.seen.borrow().len(), MAX_PAGES);
    }

    #[test]
    fn no_observation_is_accepted_as_a_fence() {
        let owner = Fence {
            attempt: "attempt-1".into(),
            epoch: 3,
        };
        let all: Vec<_> = [
            ActuatorObservation::ExecutionStopped,
            ActuatorObservation::ExecutionDeleted,
            ActuatorObservation::ReplicaDeleted,
            ActuatorObservation::IdentityDeleted,
            ActuatorObservation::RoleAssignmentAbsent,
            ActuatorObservation::Unchanged(Duration::from_secs(86_400)),
        ]
        .into_iter()
        .map(ActuatorObservation::non_fence)
        .collect();
        for evidence in all.iter().map(std::slice::from_ref).chain([all.as_slice()]) {
            let refused = ActuatorStopped::from_evidence(&owner, evidence);
            assert_eq!(refused.err().unwrap().code, "actuator_fence_unproven");
        }
    }

    const APP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/contoso-reader";
    const REVISION: &str = "contoso-reader--rev1";
    const OTHER_GUID: &str = "ffffffff-1111-2222-3333-bbbbbbbbbbbb";

    fn desired() -> Value {
        let (volumes, mounts) = aca::reader_layout(1);
        let mut assigned = serde_json::Map::new();
        assigned.insert(subject().identity.resource_id, json!({}));
        json!({
            "identity": {"type": "UserAssigned", "userAssignedIdentities": assigned},
            "properties": {"template": {
                "containers": [{"name": "reader", "image": "contoso.azurecr.io/vlite:1",
                    "resources": {"cpu": 0.5, "memory": "1Gi"}, "volumeMounts": mounts}],
                "volumes": volumes
            }}
        })
    }

    fn fleet_binding() -> Binding {
        let mut b = binding();
        b.config_digest = digest::config_digest(&desired());
        b
    }

    /// Recorded ARM reads of the reader app's inventory.
    struct Inventory {
        app: Value,
        identity: Value,
        revisions: Vec<Value>,
        replicas: Vec<Value>,
    }

    impl Inventory {
        fn new() -> Self {
            let reader = subject();
            let mut app = desired();
            app["id"] = json!(APP);
            app["etag"] = json!("\"app-etag-1\"");
            app["identity"]["userAssignedIdentities"][reader.identity.resource_id.as_str()] = json!({
                "clientId": reader.identity.client_id,
                "principalId": reader.principal
            });
            let secrets: Vec<Value> = aca::reader_delivery(&desired())
                .unwrap()
                .unwrap()
                .projections
                .into_iter()
                .map(|(name, _)| json!({ "name": name }))
                .collect();
            app["properties"]["configuration"] = json!({ "secrets": secrets });
            Self {
                app,
                identity: json!({
                    "id": reader.identity.resource_id,
                    "type": "Microsoft.ManagedIdentity/userAssignedIdentities",
                    "properties": {
                        "tenantId": reader.directory_tenant,
                        "principalId": reader.principal,
                        "clientId": reader.identity.client_id
                    }
                }),
                revisions: vec![revision_item(REVISION, true, 1)],
                replicas: vec![Self::replica_item("replica-0")],
            }
        }

        fn replica_item(name: &str) -> Value {
            RunningReplica::sample(
                &format!("{APP}/revisions/{REVISION}/replicas"),
                name,
                "reader",
            )
        }

        fn arm(&self) -> Recorded {
            let reader = subject().identity.resource_id;
            let body = |value: &Value| serde_json::to_vec(value).unwrap();
            let mut pages = reader_only().pages;
            pages.extend([
                (
                    key(&format!("{BASE}{APP}?api-version={ACA_API}")),
                    200,
                    body(&self.app),
                ),
                (
                    key(&format!("{BASE}{reader}?api-version={IDENTITY_API}")),
                    200,
                    body(&self.identity),
                ),
                (
                    key(&format!("{BASE}{APP}/revisions?api-version={ACA_API}")),
                    200,
                    page(self.revisions.clone(), None),
                ),
                (
                    key(&format!(
                        "{BASE}{APP}/revisions/{REVISION}/replicas?api-version={ACA_API}"
                    )),
                    200,
                    page(self.replicas.clone(), None),
                ),
            ]);
            let mut reads = arm(pages);
            reads.attested_lease = Some(Duration::from_secs(30));
            reads
        }
    }

    fn revision_item(name: &str, active: bool, replicas: u64) -> Value {
        json!({
            "id": format!("{APP}/revisions/{name}"),
            "name": name,
            "type": REVISION_TYPE,
            "properties": {
                "active": active,
                "replicas": replicas,
                "template": desired()["properties"]["template"].clone()
            }
        })
    }

    fn fleet(reads: &Recorded) -> ArmFleet<'_> {
        ArmFleet {
            observer: observer(),
            arm: reads,
            actuators: actuators(),
            desired: desired(),
        }
    }

    fn read(reads: &Recorded) -> Result<Read<PlatformFleet>, ApiError> {
        fleet(reads).read_fleet(&Request::new(&fleet_binding())?)
    }

    #[track_caller]
    fn unproven_read(result: Result<Read<PlatformFleet>, ApiError>) {
        assert_eq!(result.err().unwrap().code, "reader_evidence_unproven");
    }

    fn collect(reads: &Recorded) -> Result<FleetObservation, ApiError> {
        let b = fleet_binding();
        let scope = collect_scope(&b, &Permissions(|r: &Request| Ok(recorded(r, access()))))?;
        collect_fleet(
            &scope,
            APP,
            &fleet(reads),
            &ServingReads(|r: &Request, _: &PlatformFleet| Ok(recorded(r, serving(APP, REVISION)))),
        )
    }

    #[test]
    fn the_reader_fleet_is_read_from_arm_and_collected() {
        let reads = Inventory::new().arm();
        let fleet = read(&reads).unwrap();
        assert!(matches!(fleet.completeness, Completeness::Complete));
        let mut changed = Inventory::new();
        changed.app["etag"] = json!("\"app-etag-2\"");
        assert_ne!(fleet.version, read(&changed.arm()).unwrap().version);
        assert!(fleet.remaining_lease <= Duration::from_millis(1_000));
        assert_eq!(fleet.value.subject, subject());
        assert_eq!(fleet.value.config_digest, fleet_binding().config_digest);
        assert_eq!(
            fleet.value.replicas,
            vec![("replica-0".to_string(), REVISION.to_string())]
        );
        assert_eq!(collect(&reads).unwrap().replicas.len(), 1);
    }

    #[test]
    fn replica_readiness_and_restarts_are_not_hidden_by_an_unchanged_app_etag() {
        for (path, wrong) in [
            ("/properties/runningState", json!("NotRunning")),
            ("/properties/containers/0/ready", json!(false)),
            ("/properties/containers/0/started", json!(false)),
            ("/properties/containers/0/runningState", json!("Waiting")),
            ("/properties/containers/0/containerId", json!(" ")),
            ("/properties/containers/0/restartCount", json!(null)),
            ("/properties/containers/0/name", json!("sidecar")),
        ] {
            let mut inventory = Inventory::new();
            *inventory.replicas[0].pointer_mut(path).unwrap() = wrong;
            assert_eq!(
                read(&inventory.arm()).err().map(|e| e.code),
                Some("reader_evidence_unproven"),
                "{path}"
            );
        }
        let mut inventory = Inventory::new();
        let before = read(&inventory.arm()).unwrap();
        let container = &mut inventory.replicas[0]["properties"]["containers"][0];
        container["containerId"] = json!("containerd://replacement");
        let after = read(&inventory.arm()).unwrap();
        assert_eq!(before.value.replicas, after.value.replicas);
        assert_ne!(before.version, after.version);
        inventory.replicas[0]["properties"]["containers"][0]["restartCount"] = json!(1);
        assert_ne!(after.version, read(&inventory.arm()).unwrap().version);
    }

    #[test]
    fn an_explicit_reader_profile_is_not_replaced_by_the_consumption_default() {
        let mut body = desired();
        body["properties"]["workloadProfileName"] = json!("D4");
        let mut item = revision_item(REVISION, true, 1);
        assert!(!aca::storage_drift(Some(&body), &item));
        item["properties"]["workloadProfileName"] = json!("D4");
        assert!(!aca::storage_drift(Some(&body), &item));
        item["properties"]["workloadProfileName"] = json!("Consumption");
        assert!(aca::storage_drift(Some(&body), &item));
    }

    #[test]
    fn reader_storage_echo_must_match_on_the_app_and_revision() {
        fn properties(i: &mut Inventory, revision: bool) -> &mut Value {
            let item = if revision {
                &mut i.revisions[0]
            } else {
                &mut i.app
            };
            &mut item["properties"]
        }
        fn template(i: &mut Inventory, revision: bool) -> &mut Value {
            &mut properties(i, revision)["template"]
        }
        for revision in [false, true] {
            let mut inventory = Inventory::new();
            inventory.app["properties"]["workloadProfileName"] = json!("Consumption");
            if revision {
                properties(&mut inventory, true)["workloadProfileName"] = json!("Consumption");
            }
            template(&mut inventory, revision)["containers"][0]["resources"]["ephemeralStorage"] =
                json!("2Gi");
            read(&inventory.arm()).unwrap();
            refuses("unexpected workload profile", |i| {
                properties(i, revision)["workloadProfileName"] = json!("D4");
            });
            refuses("ambiguous workload profile", |i| {
                properties(i, revision)["WorkloadProfileName"] = json!("Consumption");
            });
            refuses("null workload profile", |i| {
                properties(i, revision)["workloadProfileName"] = Value::Null;
            });
            refuses("ambiguous cpu", |i| {
                template(i, revision)["containers"][0]["resources"]["CPU"] = json!(0.25);
            });
            refuses("wrong default", |i| {
                template(i, revision)["containers"][0]["resources"]["ephemeralStorage"] =
                    json!("1Gi");
            });
            refuses("ambiguous default", |i| {
                template(i, revision)["containers"][0]["resources"]["EphemeralStorage"] =
                    json!("2Gi");
            });
            refuses("unexpected init", |i| {
                template(i, revision)["initContainers"] = json!([{"name":"other"}]);
            });
            refuses("additional volume", |i| {
                template(i, revision)["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name":"extra","storageType":"EmptyDir"}));
            });
        }
    }

    #[test]
    fn inactive_revisions_need_a_complete_empty_replica_list() {
        let mut inventory = Inventory::new();
        inventory
            .revisions
            .push(revision_item("contoso-reader--rev0", false, 0));
        let mut reads = inventory.arm();
        unproven_read(read(&reads));
        let path = format!("{APP}/revisions/contoso-reader--rev0/replicas");
        let url = key(&format!("{BASE}{path}?api-version={ACA_API}"));
        let lingering = json!({"id":format!("{path}/old-0"), "name":"old-0"});
        reads.pages.push((url, 200, page(vec![lingering], None)));
        unproven_read(read(&reads));
        reads.pages.last_mut().unwrap().2 = page(vec![], None);
        let fleet = read(&reads).unwrap();
        assert_eq!(fleet.value.revisions.len(), 2);
        assert_eq!(fleet.value.replicas.len(), 1);
        assert_eq!(collect(&reads).unwrap().replicas.len(), 1);
    }

    #[track_caller]
    fn refuses(case: &str, change: impl FnOnce(&mut Inventory)) {
        let mut inventory = Inventory::new();
        change(&mut inventory);
        let result = read(&inventory.arm());
        assert_eq!(
            result.err().map(|e| e.code),
            Some("reader_evidence_unproven"),
            "{case}"
        );
    }

    #[test]
    fn n1_stale_replay_without_attestation_refuses() {
        let mut reads = Inventory::new().arm();
        reads.attested_lease = None;
        for _ in 0..2 {
            unproven_read(read(&reads));
        }
    }

    #[test]
    fn n2_two_observed_replicas_with_one_listed_refuses() {
        refuses("replica count mismatch", |i| {
            i.revisions[0]["properties"]["replicas"] = json!(2);
        });
    }

    #[test]
    fn n3_missing_revision_id_refuses() {
        refuses("missing revision id", |i| {
            i.revisions[0].as_object_mut().unwrap().remove("id");
        });
    }

    #[test]
    fn n3_missing_revision_type_refuses() {
        refuses("missing revision type", |i| {
            i.revisions[0].as_object_mut().unwrap().remove("type");
        });
    }

    #[test]
    fn n3_missing_replica_id_refuses() {
        refuses("missing replica id", |i| {
            i.replicas[0].as_object_mut().unwrap().remove("id");
        });
    }

    #[test]
    fn n3_malformed_last_modified_fallback_refuses() {
        refuses("malformed lastModifiedAt", |i| {
            i.app.as_object_mut().unwrap().remove("etag");
            i.app["systemData"] = json!({"lastModifiedAt": "yesterday"});
        });
    }

    #[test]
    fn n3_numeric_etag_does_not_fall_back() {
        refuses("numeric etag", |i| {
            i.app["etag"] = json!(17);
            i.app["systemData"] = json!({"lastModifiedAt": "2026-12-01T12:00:00Z"});
        });
    }

    #[test]
    fn n3_blank_etag_does_not_fall_back() {
        refuses("blank etag", |i| {
            i.app["etag"] = json!(" \t");
            i.app["systemData"] = json!({"lastModifiedAt": "2026-12-01T12:00:00Z"});
        });
    }

    #[test]
    fn n3_out_of_range_replica_count_refuses() {
        refuses("out of range replicas", |i| {
            i.revisions[0]["properties"]["replicas"] = json!(1e100);
        });
    }

    #[test]
    fn n3_fractional_replica_count_refuses() {
        refuses("fractional replicas", |i| {
            i.revisions[0]["properties"]["replicas"] = json!(1.5);
        });
    }

    #[test]
    fn attested_leases_are_capped_by_both_bounds_and_elapsed_time() {
        let mut reads = Inventory::new().arm();
        reads.identity_delay = Duration::from_nanos(1);
        for lease in [Duration::ZERO, Duration::from_nanos(1)] {
            reads.attested_lease = Some(lease);
            unproven_read(read(&reads));
        }
        reads.attested_lease = Some(Duration::from_millis(100));
        reads.identity_delay = Duration::from_millis(60);
        assert_eq!(
            read(&reads).unwrap().remaining_lease,
            Duration::from_millis(40)
        );
        reads.attested_lease = Some(Duration::from_secs(60));
        assert!(read(&reads).unwrap().remaining_lease <= Duration::from_secs(1));
        let mut source = fleet(&reads);
        source.observer.staleness_bound = Duration::from_millis(200);
        let request = Request::new(&fleet_binding()).unwrap();
        assert!(source.read_fleet(&request).unwrap().remaining_lease <= Duration::from_millis(200));
    }

    #[test]
    fn active_replica_counts_must_match_even_without_the_active_flag() {
        refuses("a deactivated revision still has a ready replica", |i| {
            i.revisions[0]["properties"]["active"] = json!(false);
        });
        refuses("running replicas make revision active", |i| {
            i.revisions[0]["properties"]["active"] = json!(false);
            i.revisions[0]["properties"]["replicas"] = json!(2);
        });
        refuses("active revision reports no replicas", |i| {
            i.revisions[0]["properties"]["replicas"] = json!(0);
        });
    }

    #[test]
    fn revision_counts_accept_only_json_u64_integers() {
        for count in [json!(-1), json!(1.0), json!(1.5), json!(1e100), json!("1")] {
            let mut item = revision_item(REVISION, true, 1);
            item["properties"]["replicas"] = count;
            assert!(revision(&item, APP, "contoso-reader--", &desired(), &desired()).is_none());
        }
        let item = revision_item(REVISION, true, u64::MAX);
        let (_, count) = revision(&item, APP, "contoso-reader--", &desired(), &desired()).unwrap();
        assert_eq!(count, u64::MAX);
    }

    #[test]
    fn last_modified_fallback_requires_a_valid_rfc3339_timestamp() {
        for timestamp in [
            "2026-12-01T12:34:56Z",
            "2024-02-29t23:59:59.123456789z",
            "2026-12-01T12:34:56+05:30",
            "2026-12-01T12:34:56.1-08:00",
            "2000-02-29T00:00:00Z",
        ] {
            let mut inventory = Inventory::new();
            inventory.app.as_object_mut().unwrap().remove("etag");
            inventory.app["systemData"] = json!({"lastModifiedAt": timestamp});
            assert_eq!(app_version(&inventory.app).as_deref(), Some(timestamp));
            read(&inventory.arm()).unwrap();
        }
        for timestamp in [
            "",
            "yesterday",
            "2026-02-29T00:00:00Z",
            "1900-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-00-01T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-12-00T00:00:00Z",
            "2026-12-01T24:00:00Z",
            "2026-12-01T12:60:00Z",
            "2026-12-01T12:00:61Z",
            "2026-12-01T12:00:00",
            "2026-12-01 12:00:00Z",
            "2026-12-01T12:00:00.Z",
            "2026-12-01T12:00:00+24:00",
            "2026-12-01T12:00:00+01:60",
            "2026-12-01T12:00:00+0100",
            "2026-12-01T12:00:00Zextra",
            "2026-12-01T12:00:00.1",
            "2026-12-01T12:00:00\u{00e9}",
        ] {
            assert!(!rfc3339(timestamp), "{timestamp}");
        }
        let fallback = json!({"lastModifiedAt": "2026-12-01T12:00:00Z"});
        assert!(app_version(&json!({"etag": null, "systemData": fallback})).is_none());
    }

    #[test]
    fn any_unproven_inventory_field_refuses() {
        let other =
            format!("{GROUP}/providers/Microsoft.ManagedIdentity/userAssignedIdentities/other");
        let reader = subject().identity.resource_id;
        let image = "/properties/template/containers/0/image";
        refuses("app not an object", |i| i.app = json!(null));
        refuses("app elsewhere", |i| i.app["id"] = json!(format!("{APP}x")));
        refuses("template drifted", |i| {
            *i.app.pointer_mut(image).unwrap() = json!("other:2")
        });
        refuses("extra identity", |i| {
            i.app["identity"]["userAssignedIdentities"][other.as_str()] =
                json!({"clientId": OTHER_GUID, "principalId": OTHER_GUID})
        });
        refuses("client echo differs", |i| {
            i.app["identity"]["userAssignedIdentities"][reader.as_str()]["clientId"] =
                json!(OTHER_GUID)
        });
        refuses("principal echo malformed", |i| {
            i.app["identity"]["userAssignedIdentities"][reader.as_str()]["principalId"] =
                json!("reader")
        });
        refuses("secret not projected", |i| {
            i.app["properties"]["configuration"]["secrets"] = json!([])
        });
        refuses("extra secret", |i| {
            i.app["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "other-g1"}))
        });
        refuses("no version", |i| {
            i.app.as_object_mut().unwrap().remove("etag");
        });
        refuses("blank version", |i| i.app["etag"] = json!(" "));
        refuses("identity elsewhere", |i| i.identity["id"] = json!(other));
        refuses("ambiguous app id", |i| i.app["Id"] = json!(other));
        refuses("ambiguous revision count", |i| {
            i.revisions[0]["properties"]["Replicas"] = json!(2)
        });
        refuses("ambiguous replica", |i| {
            i.replicas[0]["Name"] = json!("different")
        });
        refuses("ambiguous principal", |i| {
            i.app["identity"]["userAssignedIdentities"][&subject().identity.resource_id]["PrincipalId"] =
                json!(OTHER_GUID);
        });
        refuses("wrong identity type", |i| {
            i.identity["type"] = json!("Microsoft.App/containerApps")
        });
        refuses("ambiguous directory", |i| {
            i.identity["properties"]["TenantId"] = json!(OTHER_GUID)
        });
        refuses("observer principal on reader", |i| {
            i.identity["properties"]["principalId"] = json!(PRINCIPAL);
            i.app["identity"]["userAssignedIdentities"][reader.as_str()]["principalId"] =
                json!(PRINCIPAL);
        });
        refuses("tenant malformed", |i| {
            i.identity["properties"]["tenantId"] = json!("contoso")
        });
        refuses("principal differs", |i| {
            i.identity["properties"]["principalId"] = json!(OTHER_GUID)
        });
        refuses("client differs", |i| {
            i.identity["properties"]["clientId"] = json!(OTHER_GUID)
        });
        refuses("foreign revision", |i| {
            i.revisions[0]["name"] = json!("contoso-other--rev1")
        });
        refuses("revision elsewhere", |i| {
            i.revisions[0]["id"] = json!(format!("{APP}/revisions/rev9"))
        });
        refuses("revision type", |i| {
            i.revisions[0]["type"] = json!("Microsoft.App/jobs")
        });
        refuses("fractional replicas", |i| {
            i.revisions[0]["properties"]["replicas"] = json!(1.5)
        });
        refuses("no active flag", |i| {
            i.revisions[0]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("active");
        });
        refuses("duplicate revision", |i| {
            let upper = REVISION.to_ascii_uppercase();
            let mut twin = i.revisions[0].clone();
            twin["name"] = json!(upper);
            twin["id"] = json!(format!("{APP}/revisions/{upper}"));
            i.revisions.push(twin);
        });
        refuses("malformed replica", |i| {
            i.replicas[0] = json!({"name": "replica_0"})
        });
        refuses("replica elsewhere", |i| {
            i.replicas[0]["id"] = json!(format!(
                "{APP}/revisions/contoso-reader--rev9/replicas/replica-0"
            ))
        });
        refuses("duplicate replica", |i| {
            let twin = i.replicas[0].clone();
            i.replicas.push(twin);
        });
        refuses("two replicas report one container", |i| {
            let mut other = Inventory::replica_item("replica-1");
            other["properties"]["containers"][0]["containerId"] =
                i.replicas[0]["properties"]["containers"][0]["containerId"].clone();
            i.revisions[0]["properties"]["replicas"] = json!(2);
            i.replicas.push(other);
        });
        refuses("unexpected init container", |i| {
            i.replicas[0]["properties"]["initContainers"] = json!([{"name":"extra"}]);
        });
    }

    #[test]
    fn an_unbound_or_unreadable_fleet_read_refuses() {
        let reads = Inventory::new().arm();
        let request = || Request::new(&fleet_binding()).unwrap();
        let mut elsewhere = request();
        elsewhere.binding.config_digest = "3".repeat(64);
        unproven_read(fleet(&reads).read_fleet(&elsewhere));
        let mut generation = request();
        generation.binding.delivery_generation = 2;
        unproven_read(fleet(&reads).read_fleet(&generation));
        let mut expired = request();
        expired.binding.staleness_bound_ms = 0;
        unproven_read(fleet(&reads).read_fleet(&expired));
        let mut drifted = fleet(&reads);
        drifted.desired["properties"]["template"]["containers"][0]["image"] = json!("other:2");
        unproven_read(drifted.read_fleet(&request()));
        let mut same = fleet(&reads);
        same.observer.identity = subject().identity;
        unproven_read(same.read_fleet(&request()));

        let mut anonymous = Inventory::new().arm();
        anonymous.subject = None;
        unproven_read(read(&anonymous));
        let mut failing = Inventory::new().arm();
        for page in failing
            .pages
            .iter_mut()
            .filter(|(url, ..)| url.contains("/revisions?"))
        {
            page.1 = 500;
        }
        unproven_read(read(&failing));
        let mut missing = Inventory::new().arm();
        missing
            .pages
            .retain(|(url, ..)| !url.contains("/replicas?"));
        unproven_read(read(&missing));
    }

    #[test]
    fn a_fleet_disagreeing_with_scope_or_serving_refuses_collection() {
        let mut tenant = Inventory::new();
        tenant.identity["properties"]["tenantId"] = json!(OTHER_GUID);
        let reads = tenant.arm();
        unproven_read(read(&reads));
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );

        let mut replica = Inventory::new();
        replica.replicas[0] = Inventory::replica_item("replica-1");
        let reads = replica.arm();
        assert!(read(&reads).is_ok());
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );

        let mut stale = Inventory::new();
        *stale.revisions[0]
            .pointer_mut("/properties/template/containers/0/image")
            .unwrap() = json!("other:2");
        let reads = stale.arm();
        assert!(read(&reads).is_ok());
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );

        let mut idle = Inventory::new();
        idle.revisions[0] = revision_item(REVISION, false, 0);
        idle.replicas.clear();
        let reads = idle.arm();
        assert!(read(&reads).unwrap().value.replicas.is_empty());
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );
    }
}
