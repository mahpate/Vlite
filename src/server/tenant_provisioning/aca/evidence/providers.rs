//! OD-002 read-only ARM evidence providers (option A item 1). Offline only:
//! [`ArmGet`] has no production implementation and nothing here is wired
//! into a production path, so every live collector still refuses.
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
use crate::server::tenant_provisioning::{NonFenceEvidence, aca, digest, resource_id};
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

/// A GET-only ARM transport authenticated as the observer. There is no
/// mutating method, and no production implementation in this slice.
pub(in crate::server::tenant_provisioning) trait ArmGet {
    /// The authenticated subject the transport's credential resolves to.
    fn identity(&self) -> Result<Subject, ApiError>;
    /// One GET of `url`: the HTTP status and body.
    fn get(&self, url: &Url) -> Result<(u16, Vec<u8>), ApiError>;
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
    let separate = |other: &Identity| !observer.identity.shares(other);
    if !observer.identity.valid()
        || !resource_group(&observer.resource_group)
        || observer.staleness_bound.is_zero()
        || actuators.is_empty()
        || !actuators.iter().all(Identity::valid)
        || !separate(&binding.identity)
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
    let field = |name: &str| item.get("properties").and_then(|p| p.get(name));
    let text = |name: &str| field(name).and_then(Value::as_str);
    let absent = |name: &str| field(name).is_none_or(Value::is_null);
    text("roleDefinitionId").is_some_and(|role| role.eq_ignore_ascii_case(&reader))
        && text("scope").is_some_and(|scope| scope.eq_ignore_ascii_case(group))
        && text("principalId") == Some(principal)
        && absent("condition")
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
        let value = page
            .get("value")
            .and_then(Value::as_array)
            .ok_or_else(unproven)?;
        items.extend(value.iter().cloned());
        next = match page.get("nextLink") {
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
    (under && url.path().eq_ignore_ascii_case(path) && pinned(&url) == expected).then_some(url)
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
/// revision and every replica of each active revision. A bounded-staleness
/// observation, never a fence and never filled from `desired`: a field the
/// read does not show exactly refuses `reader_evidence_unproven`.
///
/// Doc-derived and unqualified (design PRD OD-002): the replica list path
/// and shape, the managed-identity resource API version and its
/// `tenantId`/`principalId`/`clientId` shape, and the app `etag` (else
/// `systemData.lastModifiedAt`) as the read version.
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
        let started = Instant::now();
        let binding = &request.binding;
        check_grant(&self.observer, self.arm, binding, &self.actuators)?;
        let (value, version) = self.inventory(binding)?;
        let bound = self
            .observer
            .staleness_bound
            .min(Duration::from_millis(binding.staleness_bound_ms));
        let remaining_lease = bound
            .checked_sub(started.elapsed())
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
    fn inventory(&self, binding: &Binding) -> Result<(PlatformFleet, String), ApiError> {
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
        let revisions = self.revisions(&binding.app, name, desired, &app)?;
        let mut replicas = Vec::new();
        let mut names = BTreeSet::new();
        for revision in revisions.iter().filter(|r| r.active) {
            for replica in self.replicas(&binding.app, &revision.name)? {
                if !names.insert(replica.to_ascii_lowercase()) {
                    return Err(unproven());
                }
                replicas.push((replica, revision.name.clone()));
            }
        }
        let fleet = PlatformFleet {
            target_generation: binding.target_generation,
            subject,
            app: binding.app.clone(),
            config_digest,
            delivery_generation: delivery.generation,
            revisions,
            replicas,
        };
        Ok((fleet, version))
    }

    /// The reader identity's authenticated directory mapping: the app's one
    /// user-assigned identity is the bound one, and the identity resource's
    /// own read agrees with the app's echo.
    fn reader(&self, binding: &Binding, app: &Value) -> Result<Subject, ApiError> {
        let want = &binding.identity;
        let assigned = app
            .get("identity")
            .and_then(|i| i.get("userAssignedIdentities"))
            .and_then(Value::as_object)
            .ok_or_else(unproven)?;
        let mut entries = assigned.iter();
        let (Some((id, echo)), None) = (entries.next(), entries.next()) else {
            return Err(unproven());
        };
        let text =
            |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
        let echoed = text(echo, "principalId").filter(|p| guid(p));
        if !id.eq_ignore_ascii_case(&want.resource_id)
            || text(echo, "clientId").as_deref() != Some(want.client_id.as_str())
            || echoed.is_none()
        {
            return Err(unproven());
        }
        let found = object(self.arm, &want.resource_id, IDENTITY_API)?;
        let properties = found.get("properties").ok_or_else(unproven)?;
        let tenant = text(properties, "tenantId").filter(|t| guid(t));
        let principal = text(properties, "principalId");
        match tenant {
            Some(tenant)
                if principal == echoed
                    && text(properties, "clientId").as_deref() == Some(want.client_id.as_str()) =>
            {
                Ok(Subject {
                    identity: want.clone(),
                    directory_tenant: tenant,
                    principal: principal.ok_or_else(unproven)?,
                })
            }
            _ => Err(unproven()),
        }
    }

    /// Every listed revision of `app`, mirroring the ARM adapter's revision
    /// grammar; any malformed, foreign or duplicate item refuses.
    fn revisions(
        &self,
        app: &str,
        name: &str,
        desired: &Value,
        found: &Value,
    ) -> Result<Vec<Revision>, ApiError> {
        let url = Url::parse(&format!("{BASE}{app}/revisions?api-version={ACA_API}"))
            .map_err(|_| unproven())?;
        let prefix = format!("{name}--");
        let mut seen = BTreeSet::new();
        let mut revisions = Vec::new();
        for item in list(self.arm, url)? {
            let revision = revision(&item, app, &prefix, desired, found).ok_or_else(unproven)?;
            if !seen.insert(revision.name.to_ascii_lowercase()) {
                return Err(unproven());
            }
            revisions.push(revision);
        }
        Ok(revisions)
    }

    /// Every listed replica name of `revision`; any malformed, foreign or
    /// duplicate item refuses.
    fn replicas(&self, app: &str, revision: &str) -> Result<Vec<String>, ApiError> {
        let path = format!("{app}/revisions/{revision}/replicas");
        let url =
            Url::parse(&format!("{BASE}{path}?api-version={ACA_API}")).map_err(|_| unproven())?;
        let mut seen = BTreeSet::new();
        let mut replicas = Vec::new();
        for item in list(self.arm, url)? {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(unproven)?;
            let id_ok = match item.get("id") {
                None => true,
                Some(Value::String(id)) => id.eq_ignore_ascii_case(&format!("{path}/{name}")),
                Some(_) => false,
            };
            if !safe_name(name) || !id_ok || !seen.insert(name.to_ascii_lowercase()) {
                return Err(unproven());
            }
            replicas.push(name.to_owned());
        }
        Ok(replicas)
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
    let echoed = found.get("id").and_then(Value::as_str);
    if !found.is_object() || !echoed.is_some_and(|echoed| echoed.eq_ignore_ascii_case(id)) {
        return Err(unproven());
    }
    Ok(found)
}

/// The app's `etag`, else its `systemData.lastModifiedAt`; nonblank.
fn app_version(app: &Value) -> Option<String> {
    let nonblank = |v: Option<&Value>| {
        v.and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    };
    nonblank(app.get("etag")).or_else(|| nonblank(app.pointer("/systemData/lastModifiedAt")))
}

fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// The ARM adapter's revision grammar: a name `{app}--{suffix}`, an `id`
/// (when listed) `{app id}/revisions/{name}`, a `type` (when listed)
/// [`REVISION_TYPE`], a boolean `active`, a whole replica count and an
/// object template. Active while flagged or running replicas; its digest
/// is the app's with this revision's template.
fn revision(
    item: &Value,
    id: &str,
    prefix: &str,
    desired: &Value,
    found: &Value,
) -> Option<Revision> {
    let name = item.get("name")?.as_str()?;
    let own = name.len() > prefix.len()
        && name
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix));
    if !own || !safe_name(name) {
        return None;
    }
    match item.get("id") {
        None => {}
        Some(Value::String(listed))
            if listed.eq_ignore_ascii_case(&format!("{id}/revisions/{name}")) => {}
        Some(_) => return None,
    }
    match item.get("type") {
        None => {}
        Some(Value::String(listed)) if listed.eq_ignore_ascii_case(REVISION_TYPE) => {}
        Some(_) => return None,
    }
    let properties = item.get("properties")?;
    let flagged = properties.get("active")?.as_bool()?;
    let count = properties.get("replicas")?;
    let replicas = count.as_u64().or_else(|| {
        count
            .as_f64()
            .filter(|n| *n >= 0.0 && n.fract() == 0.0)
            .map(|n| n as u64)
    })?;
    let template = properties.get("template").filter(|t| t.is_object())?;
    let mut shadow = found.clone();
    shadow
        .as_object_mut()?
        .entry("properties")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()?
        .insert("template".into(), template.clone());
    Some(Revision {
        name: name.into(),
        active: flagged || replicas > 0,
        config_digest: digest::observed_digest(desired, &shadow),
    })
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
    }

    impl ArmGet for Recorded {
        fn identity(&self) -> Result<Subject, ApiError> {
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
    fn any_grant_other_than_a_sole_unconditioned_group_reader_refuses() {
        let mut conditioned = grant(GROUP, READER_ROLE);
        conditioned["properties"]["condition"] = json!("@Resource[x] == 'y'");
        let mut delegated = grant(GROUP, READER_ROLE);
        delegated["properties"]["delegatedManagedIdentityResourceId"] = json!(OBSERVER);
        let mut other_principal = grant(GROUP, READER_ROLE);
        other_principal["properties"]["principalId"] = json!(subject().principal);
        let mut untyped = grant(GROUP, READER_ROLE);
        untyped["properties"]["scope"] = json!(7);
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
            vec![json!({ "id": "x" })],
        ] {
            refused(check(&arm(vec![(first(), 200, page(items, None))])));
        }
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
                "containers": [{"name": "reader", "image": "contoso.azurecr.io/vlite:1", "volumeMounts": mounts}],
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
                    "properties": {
                        "tenantId": reader.directory_tenant,
                        "principalId": reader.principal,
                        "clientId": reader.identity.client_id
                    }
                }),
                revisions: vec![revision_item(REVISION, true, 1)],
                replicas: vec![json!({
                    "id": format!("{APP}/revisions/{REVISION}/replicas/replica-0"),
                    "name": "replica-0"
                })],
            }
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
            arm(pages)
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
            &ServingReads(|r: &Request| Ok(recorded(r, serving(APP, REVISION)))),
        )
    }

    #[test]
    fn the_reader_fleet_is_read_from_arm_and_collected() {
        let reads = Inventory::new().arm();
        let fleet = read(&reads).unwrap();
        assert!(matches!(fleet.completeness, Completeness::Complete));
        assert_eq!(fleet.version, "\"app-etag-1\"");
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
    fn inactive_revisions_are_listed_but_not_read_for_replicas() {
        let mut inventory = Inventory::new();
        inventory
            .revisions
            .push(revision_item("contoso-reader--rev0", false, 0));
        let reads = inventory.arm();
        let fleet = read(&reads).unwrap();
        assert_eq!(fleet.value.revisions.len(), 2);
        assert_eq!(fleet.value.replicas.len(), 1);
        assert!(reads.seen.borrow().iter().all(|url| !url.contains("rev0")));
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
        assert!(read(&reads).is_ok());
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );

        let mut replica = Inventory::new();
        replica.replicas[0] = json!({"name": "replica-1"});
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
        let reads = idle.arm();
        assert!(read(&reads).unwrap().value.replicas.is_empty());
        assert_eq!(
            collect(&reads).err().unwrap().code,
            "reader_evidence_unproven"
        );
    }
}
