//! Create-fence trust boundary: proof that, at the time of the read, no
//! principal other than the actuator identity and the operator's explicitly
//! trusted administrators can create a container app in the provisioning
//! resource group, act as the actuator identity, or change who can.
//!
//! The bound create (`arm::with_bound_creates`) cannot stop a foreign PUT
//! that races its pre-read; it only detects it afterwards through
//! `systemData.createdBy`. That detection is an ownership proof only when
//! every principal that could issue such a PUT is either this operation's
//! actuator (serialized by the journal: one create per name per operation,
//! never re-sent after an unknown outcome) or a trusted administrator.
//! Trusted administrators (and Azure root/tenant administrators, who can
//! elevate above any scope) are a stated trust assumption, not something
//! application code can fence.
//!
//! The evaluator is pure: it reads ARM's role-assignment, PIM eligibility
//! and role-definition listings for each surface and over-approximates
//! effective rights. A permission block grants a privileged action when
//! any `actions` pattern matches it and no `notActions` pattern does;
//! conditions are ignored when checking for disallowed grants. A paged
//! listing, an unknown role definition, a malformed principal or a
//! group/unknown principal type outside the trusted set refuses
//! `isolation_unproven`. Only principals
//! holding a role-assignment write (trusted, by this check) can change the
//! result after the read, which is what makes the read a usable fence.
//!
//! Absence of `*/write` does not prove a principal cannot act as the
//! actuator: `jobs/start/action` may override a job's image, command and
//! environment and run it as the job's identity, `getAuthToken/action`
//! opens exec/console into a running replica (and its identity endpoint),
//! and session pools, sandboxes, Dapr components, source control and
//! builds run code too. Rather than enumerate a moving list, **every
//! non-read `Microsoft.App` action** is privileged: an `actions` pattern
//! that can match a `Microsoft.App/` action not ending in `/read` grants
//! it, and `notActions` are not credited against this class (fail closed).
//! The actuator may hold only exact `containerApps/write` and
//! `managedEnvironments/join/action` literals. To prove create access, the
//! provisioning group listing must show an active, unconditional assignment
//! that grants app write at exactly that group. PIM eligibility contributes
//! only to the check for disallowed grants.
//!
//! The surfaces are the provisioning group, the actuator identity, each
//! declared host (a container app the identity is attached to, such as the
//! control app) and each host's managed environment, read from the host
//! itself; a host that does not carry the identity refuses. That the
//! identity is attached to no undeclared compute is a stated trust
//! assumption: ARM cannot list an identity's attachments, and attaching it
//! anew needs `assign/action`, which is privileged here.
//!
//! **Attested inherited grants (opt-in).** In a shared subscription, owners
//! and contributors inherited from the tenant root, a management group or
//! the subscription are typically outside the operator's control and not
//! enumerable as trusted administrators. An operator may instead attest a
//! named set of such principals (`Boundary::inherited`). A privileged grant
//! held by an attested principal is then skipped only when its scope is
//! exactly `/`, a management group or the provisioning group's own
//! subscription. The attestation never covers the actuator (refused when
//! built), a grant at or below any resource group, or an unnamed
//! principal, so a new inherited principal still refuses. The attested
//! principals become an added stated trust assumption, like the trusted
//! administrators. The digest of an attested result uses its own domain
//! (`vlite.isolation/2-attested`) and binds the attester and the sorted
//! principals; without an attestation the digest is unchanged from v1.
//!
//! **Relaxed built-in actuator role (opt-in).** A subscription at its
//! custom role definition limit cannot hold the narrow actuator role. An
//! operator may instead name built-in roles from the fixed [`RELAXABLE`]
//! allowlist (today only Container Apps Contributor) in
//! `Boundary::relaxed`. The actuator may then hold such a role in place of
//! the exact-literal grants, but only when ARM reports the definition as a
//! `BuiltInRole`, it carries no privileged action, the holder is the
//! actuator as a service principal, and the grant's scope is the
//! provisioning group or a resource in it. The same create proof requirement
//! applies to this role. The same role anywhere else (a sibling
//! group, a host's group, the subscription, a management group, `/` or no
//! scope), held by any other principal, or an unlisted or custom role
//! refuses as before. The relaxed actuator may also delete, restart, exec
//! into and list the secrets of any app in the provisioning group, and
//! manage classic alert rules there: a stated, accepted widening. The
//! digest uses its own domain (`vlite.isolation/3-relaxed`) and binds the
//! sorted role GUIDs; strict and attested digests are unchanged.
//!
//! **Workload identities (opt-in).** Only the actuator may use the built-in
//! Managed Identity Operator exception, on each named workload identity
//! itself, never on the group or the actuator. Read each identity's own
//! grants and require an active unconditional assignment there. The create
//! adapter checks the actual app's identity against this proof.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Any action matching a non-read `Microsoft.App` operation.
const APP_CONTROL: &str = "Microsoft.App/* (any non-read action)";
const APP_WRITE: &str = "Microsoft.App/containerApps/write";
const ENVIRONMENT_JOIN: &str = "Microsoft.App/managedEnvironments/join/action";
const ASSIGN: &str = "Microsoft.ManagedIdentity/userAssignedIdentities/assign/action";
const OPERATOR_ASSIGN: &str = "Microsoft.ManagedIdentity/userAssignedIdentities/*/assign/action";
const IDENTITY_OPERATOR: &str = "f1a07417-d97a-45cb-824c-7a7467783830";

/// Actions outside `Microsoft.App` that let a principal run code as the
/// actuator identity or change the grants themselves.
const PRIVILEGED: &[&str] = &[
    "Microsoft.Authorization/roleAssignments/write",
    "Microsoft.Authorization/roleDefinitions/write",
    "Microsoft.Authorization/roleEligibilitySchedules/write",
    "Microsoft.Authorization/roleEligibilityScheduleRequests/write",
    "Microsoft.Authorization/roleAssignmentScheduleRequests/write",
    ASSIGN,
    "Microsoft.ManagedIdentity/userAssignedIdentities/write",
    "Microsoft.ManagedIdentity/userAssignedIdentities/federatedIdentityCredentials/write",
];
/// The only privileged actions the actuator itself may hold, each granted
/// by its exact literal.
const ACTUATOR_MAY: &[&str] = &[APP_WRITE, ENVIRONMENT_JOIN];
/// Built-in role definition GUIDs an operator may name in
/// [`Boundary::relaxed`]: Container Apps Contributor.
const RELAXABLE: &[&str] = &["358470bc-b998-42bd-ab17-a7e34c199c0f"];
/// The only rights a relaxed role may carry: no privileged action.
const RELAXED_MAY: &[&str] = &[APP_CONTROL, APP_WRITE, ENVIRONMENT_JOIN];

/// The operator-declared boundary (object IDs, lowercase GUIDs).
#[derive(Clone, Debug)]
pub(in super::super) struct Boundary {
    pub(in super::super) resource_group: String,
    pub(in super::super) actuator_object_id: String,
    pub(in super::super) trusted_admins: BTreeSet<String>,
    /// Container apps the actuator identity is attached to.
    pub(in super::super) hosts: Vec<String>,
    /// Principals the operator attests may hold privileged grants inherited
    /// from above every resource group.
    pub(in super::super) inherited: Option<Attestation>,
    /// Built-in role GUIDs from [`RELAXABLE`] the actuator may hold at the
    /// provisioning group in place of the exact-literal grants. Empty is
    /// strict mode.
    pub(in super::super) relaxed: BTreeSet<String>,
    pub(in super::super) workload_identities: BTreeSet<String>,
}

pub(in super::super) fn workload_identities(
    ids: &[String],
    group: &str,
    actuator: &str,
) -> Option<BTreeSet<String>> {
    let set: BTreeSet<_> = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
    (!set.is_empty()
        && set.len() == ids.len()
        && set.iter().all(|id| {
            reader_inputs::user_assigned(id)
                && in_group(group, id)
                && !id.eq_ignore_ascii_case(actuator)
        }))
    .then_some(set)
}

/// A well-formed relaxed set: at least one distinct GUID, each in
/// [`RELAXABLE`]. GUIDs are lowercased.
pub(in super::super) fn relaxed_roles(roles: &[String]) -> Option<BTreeSet<String>> {
    let set = roles
        .iter()
        .map(|role| guid(role))
        .collect::<Option<BTreeSet<_>>>()?;
    (!set.is_empty()
        && set.len() == roles.len()
        && set.iter().all(|role| RELAXABLE.contains(&role.as_str())))
    .then_some(set)
}

/// `Some(true)` when `scope` is exactly `group` (lowercase), `Some(false)`
/// when it is a resource in it, else `None`.
fn within(scope: &str, group: &str) -> Option<bool> {
    let lower = scope.to_ascii_lowercase();
    let rest = lower.strip_prefix(group)?;
    if rest.is_empty() {
        Some(true)
    } else {
        rest.starts_with("/providers/").then_some(false)
    }
}

/// The operator's attestation that `principals` (object IDs) may hold
/// privileged grants at the tenant root, a management group or the
/// surface's subscription. It never covers a grant at or below a resource
/// group, the actuator, or a principal it does not name.
#[derive(Clone, Debug)]
pub(in super::super) struct Attestation {
    pub(in super::super) attested_by: String,
    pub(in super::super) principals: BTreeSet<String>,
}

/// A well-formed attestation: a named attester and at least one distinct
/// GUID principal, none of them the actuator. Principals are lowercased.
pub(in super::super) fn attestation(
    attested_by: &str,
    principals: &[String],
    actuator_object_id: &str,
) -> Option<Attestation> {
    let actuator = guid(actuator_object_id)?;
    let set = principals
        .iter()
        .map(|p| guid(p))
        .collect::<Option<BTreeSet<_>>>()?;
    (text(attested_by)
        && !set.is_empty()
        && set.len() == principals.len()
        && !set.contains(&actuator))
    .then(|| Attestation {
        attested_by: attested_by.to_owned(),
        principals: set,
    })
}

/// Whether a grant's `scope` is exactly the tenant root, a management
/// group, or the subscription holding `group` (lowercase): strictly above
/// every resource group, never at or below one.
fn above(scope: &str, group: &str) -> bool {
    if scope == "/" {
        return true;
    }
    match scope.split('/').collect::<Vec<_>>().as_slice() {
        ["", subscriptions, sub] if subscriptions.eq_ignore_ascii_case("subscriptions") => {
            guid(sub).is_some_and(|sub| group.split('/').nth(2) == Some(sub.as_str()))
        }
        ["", providers, namespace, groups, name]
            if providers.eq_ignore_ascii_case("providers")
                && namespace.eq_ignore_ascii_case("Microsoft.Management")
                && groups.eq_ignore_ascii_case("managementGroups") =>
        {
            !name.is_empty()
                && name.len() <= 90
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_().".contains(c))
        }
        _ => false,
    }
}

/// One ARM scope's raw listings: role assignments (unfiltered at the scope,
/// so at, above and below it), PIM eligibility instances and the role
/// definitions they reference.
pub(in super::super) struct Surface<'a> {
    pub(in super::super) scope: &'a str,
    pub(in super::super) assignments: &'a [u8],
    pub(in super::super) eligibilities: &'a [u8],
    pub(in super::super) definitions: &'a [u8],
}

/// The boundary held for these exact listings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct Isolated {
    pub(in super::super) resource_group: String,
    pub(in super::super) actuator_object_id: String,
    pub(in super::super) workload_identities: BTreeSet<String>,
    pub(in super::super) digest: String,
}

fn unproven(detail: &'static str) -> ApiError {
    conflict("isolation_unproven", detail)
}

fn guid(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let ok = lower.len() == 36
        && lower.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    ok.then_some(lower)
}

/// A strict resource group ID, or a user-assigned identity, container app
/// or managed environment in one.
fn scope(id: &str) -> bool {
    let s: Vec<&str> = id.split('/').collect();
    let fixed = |i: usize, want: &str| s.get(i).is_some_and(|v| v.eq_ignore_ascii_case(want));
    let plain = |v: &str, max: usize| {
        (1..=max).contains(&v.len())
            && v.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.()".contains(&c))
            && !v.ends_with('.')
    };
    let group = s.first() == Some(&"")
        && fixed(1, "subscriptions")
        && s.get(2).is_some_and(|v| guid(v).is_some())
        && fixed(3, "resourceGroups")
        && s.get(4).is_some_and(|v| plain(v, 90));
    group
        && match s.len() {
            5 => true,
            9 => {
                fixed(5, "providers")
                    && ((fixed(6, "Microsoft.ManagedIdentity")
                        && fixed(7, "userAssignedIdentities"))
                        || (fixed(6, "Microsoft.App")
                            && (fixed(7, "containerApps") || fixed(7, "managedEnvironments"))))
                    && plain(s[8], 128)
            }
            _ => false,
        }
}

fn kind(id: &str, provider: &str, kind: &str) -> bool {
    let s: Vec<&str> = id.split('/').collect();
    scope(id)
        && s.len() == 9
        && s[6].eq_ignore_ascii_case(provider)
        && s[7].eq_ignore_ascii_case(kind)
}

/// Whether `pattern` can match some `Microsoft.App/` action that does not
/// end in `/read`.
fn app_control(pattern: &str) -> bool {
    fn reaches(p: &[u8], prefix: &[u8]) -> bool {
        match (p.split_first(), prefix.split_first()) {
            (_, None) => true,
            (Some((b'*', _)), _) => true,
            (Some((c, p)), Some((d, prefix))) => c.eq_ignore_ascii_case(d) && reaches(p, prefix),
            (None, Some(_)) => false,
        }
    }
    reaches(pattern.as_bytes(), b"microsoft.app/")
        && !pattern.to_ascii_lowercase().ends_with("/read")
}

/// Case-insensitive ARM action glob (`*` matches any run of characters).
fn glob(pattern: &str, action: &str) -> bool {
    fn go(p: &[u8], a: &[u8]) -> bool {
        match p.split_first() {
            None => a.is_empty(),
            Some((b'*', rest)) => (0..=a.len()).any(|i| go(rest, &a[i..])),
            Some((c, rest)) => a
                .split_first()
                .is_some_and(|(d, tail)| c.eq_ignore_ascii_case(d) && go(rest, tail)),
        }
    }
    go(pattern.as_bytes(), action.as_bytes())
}

#[derive(Deserialize)]
struct Listing<T> {
    value: Vec<T>,
    #[serde(default, rename = "nextLink")]
    next_link: Option<String>,
}

#[derive(Deserialize)]
struct Grant {
    properties: GrantProperties,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GrantProperties {
    role_definition_id: String,
    principal_id: String,
    #[serde(default)]
    principal_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    condition: Option<Value>,
    delegated_managed_identity_resource_id: Option<String>,
}

#[derive(Deserialize)]
struct Definition {
    id: String,
    properties: DefinitionProperties,
}

#[derive(Deserialize)]
struct DefinitionProperties {
    permissions: Vec<Permission>,
    /// `BuiltInRole` or `CustomRole`, as ARM reports it.
    #[serde(default, rename = "type")]
    role_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Permission {
    #[serde(default)]
    actions: Vec<String>,
    #[serde(default)]
    not_actions: Vec<String>,
    #[serde(default)]
    data_actions: Vec<String>,
    condition: Option<Value>,
}

fn listing<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<Vec<T>, ApiError> {
    let UniqueJson(value) = serde_json::from_slice::<UniqueJson>(bytes)
        .map_err(|_| unproven("an isolation listing is not valid JSON"))?;
    let listing: Listing<T> = serde_json::from_value(value)
        .map_err(|_| unproven("an isolation listing does not match its schema"))?;
    if listing.next_link.is_some() {
        return Err(unproven(
            "an isolation listing is paged and was not read whole",
        ));
    }
    Ok(listing.value)
}

/// The definition's trailing GUID, which ARM repeats at several scopes.
fn definition_key(id: &str) -> Option<String> {
    let (prefix, name) = id.rsplit_once('/')?;
    prefix
        .to_ascii_lowercase()
        .ends_with("/providers/microsoft.authorization/roledefinitions")
        .then(|| guid(name))?
}

fn granted(definition: &Definition) -> BTreeSet<&'static str> {
    let mut rights: BTreeSet<&'static str> = PRIVILEGED
        .iter()
        .copied()
        .filter(|action| {
            definition.properties.permissions.iter().any(|p| {
                // Azure publishes the top-level assign right with an extra
                // wildcard segment. Count it even for a non-operator role.
                p.actions
                    .iter()
                    .any(|a| glob(a, action) || (*action == ASSIGN && glob(a, OPERATOR_ASSIGN)))
                    && !p.not_actions.iter().any(|n| glob(n, action))
            })
        })
        .collect();
    for action in definition
        .properties
        .permissions
        .iter()
        .flat_map(|p| &p.actions)
        .filter(|a| app_control(a))
    {
        let exact = ACTUATOR_MAY
            .iter()
            .copied()
            .find(|allowed| allowed.eq_ignore_ascii_case(action));
        rights.insert(exact.unwrap_or(APP_CONTROL));
    }
    rights
}

fn workload_operator(key: &str, definition: &Definition) -> bool {
    let [permission] = definition.properties.permissions.as_slice() else {
        return false;
    };
    key == IDENTITY_OPERATOR
        && definition.properties.role_type.as_deref() == Some("BuiltInRole")
        && permission.condition.is_none()
        && permission.data_actions.is_empty()
        && permission.not_actions.is_empty()
        && permission
            .actions
            .iter()
            .any(|a| a.eq_ignore_ascii_case(OPERATOR_ASSIGN))
        && permission.actions.iter().all(|a| {
            [
                OPERATOR_ASSIGN,
                "Microsoft.ManagedIdentity/userAssignedIdentities/*/read",
                "Microsoft.Authorization/*/read",
                "Microsoft.Insights/alertRules/*",
                "Microsoft.Resources/subscriptions/resourceGroups/read",
                "Microsoft.Resources/deployments/*",
                "Microsoft.Support/*",
            ]
            .iter()
            .any(|allowed| a.eq_ignore_ascii_case(allowed))
        })
}

fn permits_app_write(definition: &Definition, relaxed: bool) -> bool {
    // Container Apps Contributor's published pattern includes top-level PUT
    // in ARM (verified in the provisioning design); don't widen strict literals.
    const CAC_WRITE: &str = "Microsoft.App/containerApps/*/write";
    definition.properties.permissions.iter().any(|p| {
        p.actions.iter().any(|a| {
            a.eq_ignore_ascii_case(APP_WRITE) || (relaxed && a.eq_ignore_ascii_case(CAC_WRITE))
        }) && !p
            .not_actions
            .iter()
            .any(|n| glob(n, APP_WRITE) || n.eq_ignore_ascii_case(CAC_WRITE))
    })
}

/// Read-only Microsoft.Authorization GETs: `path` is a checked scope plus a
/// fixed listing suffix, or a checked role definition ID. `app` reads a
/// declared host container app (`None` when absent).
pub(in super::super) trait Rbac {
    fn authorization(&self, path: &str, api: &str) -> Result<Vec<u8>, String>;
    fn app(&self, id: &str) -> Result<Option<Value>, String>;
}

const ASSIGNMENTS_API: &str = "2022-04-01";
const ELIGIBILITY_API: &str = "2020-10-01";

/// Whether the operator's declared boundary is well formed: a resource
/// group, a user-assigned identity, at least one host container app, a GUID
/// object ID and GUID admins.
pub(in super::super) fn declared(
    resource_group: &str,
    identity: &str,
    hosts: &[String],
    actuator_object_id: &str,
    trusted_admins: &[String],
) -> bool {
    scope(resource_group)
        && resource_group.split('/').count() == 5
        && kind(
            identity,
            "Microsoft.ManagedIdentity",
            "userAssignedIdentities",
        )
        && !hosts.is_empty()
        && hosts
            .iter()
            .all(|host| kind(host, "Microsoft.App", "containerApps"))
        && guid(actuator_object_id).is_some()
        && trusted_admins.iter().all(|admin| guid(admin).is_some())
}

/// A role definition ID ARM can be asked for directly: subscription or
/// tenant scope. Management-group definitions are not read (refuse).
fn definition_path(id: &str) -> bool {
    let rest = match id.strip_prefix("/subscriptions/") {
        Some(rest) => match rest.split_once('/') {
            Some((sub, rest)) if guid(sub).is_some() => rest,
            _ => return false,
        },
        None => match id.strip_prefix('/') {
            Some(rest) => rest,
            None => return false,
        },
    };
    rest.strip_prefix("providers/Microsoft.Authorization/roleDefinitions/")
        .is_some_and(|name| guid(name).is_some())
}

/// Reads the listings of the provisioning group and the actuator identity
/// (every assignment and eligibility at, above and below each), then each
/// role definition they reference by ID, and [`evaluate`]s them. Every read
/// failure refuses `isolation_unproven`.
pub(in super::super) fn prove(
    reader: &dyn Rbac,
    boundary: &Boundary,
    identity: &str,
) -> Result<Isolated, ApiError> {
    let admins: Vec<String> = boundary.trusted_admins.iter().cloned().collect();
    if !declared(
        &boundary.resource_group,
        identity,
        &boundary.hosts,
        &boundary.actuator_object_id,
        &admins,
    ) {
        return Err(unproven("the declared isolation boundary is invalid"));
    }
    let mut scopes: Vec<String> = vec![boundary.resource_group.clone(), identity.to_owned()];
    for workload in &boundary.workload_identities {
        if workload.eq_ignore_ascii_case(identity)
            || !reader_inputs::user_assigned(workload)
            || !in_group(&boundary.resource_group, workload)
        {
            return Err(unproven(
                "the workload identity is outside the declared boundary",
            ));
        }
        scopes.push(workload.clone());
    }
    for host in &boundary.hosts {
        let app = reader
            .app(host)
            .map_err(|_| unproven("a declared host could not be read"))?
            .ok_or_else(|| unproven("a declared host does not exist"))?;
        let carries = app["identity"]["userAssignedIdentities"]
            .as_object()
            .is_some_and(|ids| ids.keys().any(|id| id.eq_ignore_ascii_case(identity)));
        if !carries {
            return Err(unproven(
                "a declared host does not carry the actuator identity",
            ));
        }
        let environment = app["properties"]["environmentId"]
            .as_str()
            .or_else(|| app["properties"]["managedEnvironmentId"].as_str())
            .filter(|id| kind(id, "Microsoft.App", "managedEnvironments"))
            .ok_or_else(|| unproven("a declared host's environment is not readable"))?;
        scopes.push(host.clone());
        scopes.push(environment.to_owned());
    }
    let mut seen = BTreeSet::new();
    scopes.retain(|scope| seen.insert(scope.to_ascii_lowercase()));
    let read = |path: String, api: &str| {
        reader
            .authorization(&path, api)
            .map_err(|_| unproven("an authorization listing could not be read"))
    };
    let mut listings = Vec::new();
    for scope in &scopes {
        let assignments = read(
            format!("{scope}/providers/Microsoft.Authorization/roleAssignments"),
            ASSIGNMENTS_API,
        )?;
        let eligibilities = read(
            format!("{scope}/providers/Microsoft.Authorization/roleEligibilityScheduleInstances"),
            ELIGIBILITY_API,
        )?;
        listings.push((scope.as_str(), assignments, eligibilities));
    }
    let mut referenced = BTreeMap::new();
    for (_, assignments, eligibilities) in &listings {
        let mut grants = listing::<Grant>(assignments)?;
        grants.extend(listing::<Grant>(eligibilities)?);
        for grant in grants {
            let id = grant.properties.role_definition_id;
            let key = definition_key(&id)
                .filter(|_| definition_path(&id))
                .ok_or_else(|| unproven("a role definition ID cannot be read"))?;
            referenced.entry(key).or_insert(id);
        }
    }
    let mut definitions = Vec::new();
    for id in referenced.into_values() {
        let bytes = read(id, ASSIGNMENTS_API)?;
        let UniqueJson(definition) = serde_json::from_slice::<UniqueJson>(&bytes)
            .map_err(|_| unproven("a role definition is not valid JSON"))?;
        definitions.push(definition);
    }
    let definitions = serde_json::to_vec(&serde_json::json!({ "value": definitions }))
        .map_err(|_| unproven("the role definitions could not be recorded"))?;
    let surfaces: Vec<Surface<'_>> = listings
        .iter()
        .map(|(scope, assignments, eligibilities)| Surface {
            scope,
            assignments,
            eligibilities,
            definitions: &definitions,
        })
        .collect();
    evaluate(boundary, &surfaces)
}

/// Whether `id` lies in the isolated resource group (ASCII
/// case-insensitively, at a segment boundary).
pub(in super::super) fn contains(isolated: &Isolated, id: &str) -> bool {
    in_group(&isolated.resource_group, id)
}

pub(in super::super) fn in_group(group: &str, id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    lower
        .strip_prefix(&group.to_ascii_lowercase())
        .is_some_and(|rest| rest.starts_with("/providers/"))
}

/// Proves `boundary` over `surfaces`, which must include the provisioning
/// resource group and the actuator identity's own resource.
pub(in super::super) fn evaluate(
    boundary: &Boundary,
    surfaces: &[Surface<'_>],
) -> Result<Isolated, ApiError> {
    if !scope(&boundary.resource_group) || boundary.resource_group.split('/').count() != 5 {
        return Err(unproven("the boundary's resource group is invalid"));
    }
    let group = boundary.resource_group.to_ascii_lowercase();
    let actuator = guid(&boundary.actuator_object_id)
        .ok_or_else(|| unproven("the boundary's actuator object ID is invalid"))?;
    let mut trusted = BTreeSet::new();
    for admin in &boundary.trusted_admins {
        trusted.insert(guid(admin).ok_or_else(|| unproven("a trusted admin ID is invalid"))?);
    }
    if trusted.contains(&actuator) {
        return Err(unproven(
            "the actuator cannot also be a trusted administrator",
        ));
    }
    if !surfaces
        .iter()
        .any(|s| s.scope.eq_ignore_ascii_case(&group))
    {
        return Err(unproven("the provisioning resource group was not read"));
    }
    if boundary.hosts.is_empty()
        || !boundary.hosts.iter().all(|host| {
            kind(host, "Microsoft.App", "containerApps")
                && surfaces.iter().any(|s| s.scope.eq_ignore_ascii_case(host))
        })
    {
        return Err(unproven("a declared actuator host was not read"));
    }
    let attested = match &boundary.inherited {
        None => None,
        Some(claim) => {
            let principals: Vec<String> = claim.principals.iter().cloned().collect();
            Some(
                attestation(&claim.attested_by, &principals, &actuator)
                    .ok_or_else(|| unproven("the inherited-grant attestation is invalid"))?,
            )
        }
    };
    let relaxed = if boundary.relaxed.is_empty() {
        BTreeSet::new()
    } else {
        let roles: Vec<String> = boundary.relaxed.iter().cloned().collect();
        relaxed_roles(&roles).ok_or_else(|| unproven("the relaxed actuator roles are invalid"))?
    };
    let mut digest = if !boundary.workload_identities.is_empty() {
        b"vlite.isolation/4-workloads\0".to_vec()
    } else if !relaxed.is_empty() {
        b"vlite.isolation/3-relaxed\0".to_vec()
    } else if attested.is_some() {
        b"vlite.isolation/2-attested\0".to_vec()
    } else {
        b"vlite.isolation/1\0".to_vec()
    };
    digest.extend_from_slice(group.as_bytes());
    digest.push(0);
    digest.extend_from_slice(actuator.as_bytes());
    for admin in &trusted {
        digest.push(0);
        digest.extend_from_slice(admin.as_bytes());
    }
    for host in &boundary.hosts {
        digest.push(1);
        digest.extend_from_slice(host.to_ascii_lowercase().as_bytes());
    }
    if let Some(attested) = &attested {
        digest.push(2);
        digest.extend_from_slice(&(attested.attested_by.len() as u64).to_be_bytes());
        digest.extend_from_slice(attested.attested_by.as_bytes());
        for principal in &attested.principals {
            digest.push(3);
            digest.extend_from_slice(principal.as_bytes());
        }
    }
    for role in &relaxed {
        digest.push(4);
        digest.extend_from_slice(role.as_bytes());
    }
    for workload in &boundary.workload_identities {
        digest.push(5);
        digest.extend_from_slice(workload.as_bytes());
    }
    let mut assigned = BTreeSet::new();
    let mut actuator_creates = false;
    for surface in surfaces {
        if !scope(surface.scope) {
            return Err(unproven("an isolation surface scope is invalid"));
        }
        for part in [
            surface.scope.as_bytes(),
            surface.assignments,
            surface.eligibilities,
            surface.definitions,
        ] {
            digest.extend_from_slice(&(part.len() as u64).to_be_bytes());
            digest.extend_from_slice(part);
        }
        let mut definitions = BTreeMap::new();
        for definition in listing::<Definition>(surface.definitions)? {
            let key = definition_key(&definition.id)
                .ok_or_else(|| unproven("a role definition ID is invalid"))?;
            let rights = granted(&definition);
            let relaxed_role = definition.properties.role_type.as_deref() == Some("BuiltInRole")
                && relaxed.contains(&key)
                && rights.iter().all(|r| RELAXED_MAY.contains(r));
            let app_write = permits_app_write(&definition, relaxed_role);
            let operator = workload_operator(&key, &definition);
            if definitions
                .insert(key, (rights, relaxed_role, app_write, operator))
                .is_some()
            {
                return Err(unproven("a role definition is listed twice"));
            }
        }
        let assignments = listing::<Grant>(surface.assignments)?;
        let eligibilities = listing::<Grant>(surface.eligibilities)?;
        for (grant, active) in assignments
            .into_iter()
            .map(|grant| (grant, true))
            .chain(eligibilities.into_iter().map(|grant| (grant, false)))
        {
            let p = grant.properties;
            let principal =
                guid(&p.principal_id).ok_or_else(|| unproven("a principal ID is invalid"))?;
            let (rights, relaxed_role, app_write, operator) = definition_key(&p.role_definition_id)
                .as_ref()
                .and_then(|key| definitions.get(key))
                .ok_or_else(|| unproven("an assignment's role definition was not read"))?;
            if rights.is_empty() || trusted.contains(&principal) {
                continue;
            }
            if attested
                .as_ref()
                .is_some_and(|a| a.principals.contains(&principal))
                && p.scope.as_deref().is_some_and(|s| above(s, &group))
            {
                continue;
            }
            if principal != actuator {
                return Err(unproven(
                    "an untrusted principal can create apps, act as the actuator or change grants",
                ));
            }
            let service_principal = p.principal_type.as_deref() == Some("ServicePrincipal");
            let scope = p.scope.as_deref();
            if *operator && service_principal {
                let id = scope
                    .map(str::to_ascii_lowercase)
                    .filter(|id| boundary.workload_identities.contains(id))
                    .ok_or_else(|| {
                        unproven("identity assignment is not scoped to a declared workload")
                    })?;
                if active
                    && p.condition.is_none()
                    && p.delegated_managed_identity_resource_id.is_none()
                    && surface.scope.eq_ignore_ascii_case(&id)
                {
                    assigned.insert(id);
                }
                continue;
            }
            let at_group = if *relaxed_role && service_principal {
                scope.and_then(|s| within(s, &group)).ok_or_else(|| {
                    unproven("the actuator holds a relaxed role outside the provisioning group")
                })?
            } else {
                if !service_principal || rights.iter().any(|r| !ACTUATOR_MAY.contains(r)) {
                    return Err(unproven(
                        "the actuator holds more than container app write and environment join, or is not a service principal",
                    ));
                }
                scope.is_some_and(|s| s.eq_ignore_ascii_case(&group))
            };
            actuator_creates |= active
                && at_group
                && surface.scope.eq_ignore_ascii_case(&group)
                && p.condition.is_none()
                && *app_write;
        }
    }
    if !actuator_creates {
        return Err(unproven(
            "the actuator holds no container app write in the boundary",
        ));
    }
    if assigned != boundary.workload_identities {
        return Err(unproven(
            "a workload identity lacks an active scoped assignment",
        ));
    }
    Ok(Isolated {
        resource_group: group,
        actuator_object_id: actuator,
        workload_identities: assigned,
        digest: sha256_hex(&digest),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const RG: &str =
        "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-prov";
    const MI: &str = "94b988dd-b106-4abe-bb48-ef184e7ea81c";
    const ADMIN: &str = "11111111-2222-3333-4444-555555555555";
    const OTHER: &str = "99999999-8888-7777-6666-555555555555";
    const WRITER: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const READER: &str = "aaaaaaaa-0000-0000-0000-000000000002";
    const OWNER: &str = "aaaaaaaa-0000-0000-0000-000000000003";

    fn def_id(guid: &str) -> String {
        format!(
            "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/providers/Microsoft.Authorization/roleDefinitions/{guid}"
        )
    }

    fn definitions(extra: &[(&str, &[&str], &[&str])]) -> Vec<u8> {
        let mut value = vec![
            json!({"id": def_id(WRITER), "properties": {"permissions": [
                {"actions": ["Microsoft.App/containerApps/write", "Microsoft.App/containerApps/read"]}]}}),
            json!({"id": def_id(READER), "properties": {"permissions": [{"actions": ["*/read"]}]}}),
            json!({"id": def_id(OWNER), "properties": {"permissions": [{"actions": ["*"]}]}}),
        ];
        for (id, actions, not_actions) in extra {
            value.push(json!({"id": def_id(id), "properties": {"permissions": [
                {"actions": actions, "notActions": not_actions}]}}));
        }
        serde_json::to_vec(&json!({ "value": value })).unwrap()
    }

    fn assignments(grants: &[(&str, &str, &str)]) -> Vec<u8> {
        let value: Vec<_> = grants
            .iter()
            .map(|(principal, kind, role)| {
                json!({"properties": {"roleDefinitionId": def_id(role), "principalId": principal,
                    "principalType": kind, "scope": RG, "condition": null}})
            })
            .collect();
        serde_json::to_vec(&json!({ "value": value })).unwrap()
    }

    fn boundary() -> Boundary {
        Boundary {
            resource_group: RG.into(),
            actuator_object_id: MI.to_uppercase(),
            trusted_admins: [ADMIN.to_owned()].into(),
            hosts: vec![HOST.into()],
            inherited: None,
            relaxed: BTreeSet::new(),
            workload_identities: BTreeSet::new(),
        }
    }

    const HOST: &str = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/ctl/providers/Microsoft.App/containerApps/control";
    const ENV: &str = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/ctl/providers/Microsoft.App/managedEnvironments/ctl-env";

    fn run(
        grants: &[(&str, &str, &str)],
        eligible: &[(&str, &str, &str)],
        defs: &[u8],
    ) -> Result<Isolated, ApiError> {
        let a = assignments(grants);
        let e = assignments(eligible);
        let none = assignments(&[]);
        evaluate(
            &boundary(),
            &[
                Surface {
                    scope: RG,
                    assignments: &a,
                    eligibilities: &e,
                    definitions: defs,
                },
                Surface {
                    scope: HOST,
                    assignments: &none,
                    eligibilities: &none,
                    definitions: defs,
                },
            ],
        )
    }

    const BASE: &[(&str, &str, &str)] = &[
        (MI, "ServicePrincipal", WRITER),
        (ADMIN, "User", OWNER),
        (OTHER, "User", READER),
        (OTHER, "Group", READER),
    ];

    #[test]
    fn strict_mode_digest_is_pinned() {
        // Without an attestation the digest is byte-identical to before.
        assert_eq!(
            run(BASE, &[], &definitions(&[])).unwrap().digest,
            "641dda6132b4ee7a05f5004f08b8ebeeaa52a8b8a9883b468f1daf050145591f"
        );
    }

    const SUBSCRIPTION: &str = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26";
    const GROUP_OF_GROUPS: &str = "/providers/Microsoft.Management/managementGroups/corp-root";
    /// A principal holding inherited rights the operator cannot remove.
    const INHERITED: &str = "77777777-6666-5555-4444-333333333333";
    const UNNAMED: &str = "66666666-5555-4444-3333-222222222222";

    fn scoped(grants: &[(&str, &str, &str, Option<&str>)]) -> Vec<u8> {
        let value: Vec<_> = grants
            .iter()
            .map(|(principal, kind, role, scope)| {
                let mut properties = json!({"roleDefinitionId": def_id(role),
                    "principalId": principal, "principalType": kind});
                if let Some(scope) = scope {
                    properties["scope"] = json!(scope);
                }
                json!({ "properties": properties })
            })
            .collect();
        serde_json::to_vec(&json!({ "value": value })).unwrap()
    }

    /// `BASE` at the group, then `extra`.
    fn with_base(extra: &[(&str, &str, &str, Option<&str>)]) -> Vec<u8> {
        let mut all: Vec<_> = BASE.iter().map(|&(p, k, r)| (p, k, r, Some(RG))).collect();
        all.extend_from_slice(extra);
        scoped(&all)
    }

    fn attested(principals: &[&str]) -> Boundary {
        Boundary {
            inherited: Some(Attestation {
                attested_by: "platform-security".into(),
                principals: principals.iter().map(|p| p.to_string()).collect(),
            }),
            ..boundary()
        }
    }

    fn judge(
        boundary: &Boundary,
        assignments: &[u8],
        eligible: &[u8],
    ) -> Result<Isolated, ApiError> {
        judge_with(boundary, assignments, eligible, &definitions(&[]))
    }

    fn judge_with(
        boundary: &Boundary,
        assignments: &[u8],
        eligible: &[u8],
        defs: &[u8],
    ) -> Result<Isolated, ApiError> {
        let none = scoped(&[]);
        evaluate(
            boundary,
            &[
                Surface {
                    scope: RG,
                    assignments,
                    eligibilities: eligible,
                    definitions: defs,
                },
                Surface {
                    scope: HOST,
                    assignments: &none,
                    eligibilities: &none,
                    definitions: defs,
                },
            ],
        )
    }

    /// Container Apps Contributor, as ARM serves it.
    const CAC: &str = "358470bc-b998-42bd-ab17-a7e34c199c0f";
    const CAC_ACTIONS: &[&str] = &[
        "Microsoft.Authorization/*/read",
        "Microsoft.Insights/alertRules/*",
        "Microsoft.App/containerApps/*/read",
        "Microsoft.App/containerApps/*/write",
        "Microsoft.App/containerApps/*/delete",
        "Microsoft.App/containerApps/*/action",
        "Microsoft.App/managedEnvironments/read",
        "Microsoft.App/managedEnvironments/*/read",
        "Microsoft.App/managedEnvironments/join/action",
        "Microsoft.App/managedEnvironments/checknameavailability/action",
        "Microsoft.App/connectedEnvironments/read",
        "Microsoft.App/connectedEnvironments/*/read",
        "Microsoft.App/connectedEnvironments/join/action",
        "Microsoft.App/connectedEnvironments/checknameavailability/action",
    ];
    /// A built-in role with the same actions that is not on the allowlist.
    const UNLISTED: &str = "aaaaaaaa-0000-0000-0000-000000000004";

    /// The base definitions, `CAC` with `role_type` and `extra` actions, and
    /// `UNLISTED` as a built-in role.
    fn relaxed_defs(role_type: Option<&str>, extra: &[&str]) -> Vec<u8> {
        let base: serde_json::Value = serde_json::from_slice(&definitions(&[])).unwrap();
        let mut value = base["value"].as_array().unwrap().clone();
        let mut actions = CAC_ACTIONS.to_vec();
        actions.extend_from_slice(extra);
        let mut properties = json!({"permissions": [{"actions": actions, "notActions": []}]});
        if let Some(role_type) = role_type {
            properties["type"] = json!(role_type);
        }
        value.push(json!({"id": def_id(CAC), "properties": properties}));
        value.push(
            json!({"id": def_id(UNLISTED), "properties": {"type": "BuiltInRole",
            "permissions": [{"actions": CAC_ACTIONS, "notActions": []}]}}),
        );
        serde_json::to_vec(&json!({ "value": value })).unwrap()
    }

    fn relaxed(roles: &[&str]) -> Boundary {
        Boundary {
            relaxed: roles.iter().map(|r| r.to_string()).collect(),
            ..boundary()
        }
    }

    /// The actuator's relaxed grant at the group, a trusted Owner and a reader.
    fn relaxed_grants(extra: &[(&str, &str, &str, Option<&str>)]) -> Vec<u8> {
        let mut all = vec![
            (MI, "ServicePrincipal", CAC, Some(RG)),
            (ADMIN, "User", OWNER, Some(RG)),
            (OTHER, "User", READER, Some(RG)),
        ];
        all.extend_from_slice(extra);
        scoped(&all)
    }

    #[test]
    fn a_relaxed_built_in_role_at_the_group_is_the_actuators_create_right() {
        let none = scoped(&[]);
        let defs = relaxed_defs(Some("BuiltInRole"), &[]);
        let proved = judge_with(&relaxed(&[CAC]), &relaxed_grants(&[]), &none, &defs).unwrap();
        assert_eq!(proved.actuator_object_id, MI);
        assert_eq!(proved.resource_group, RG.to_ascii_lowercase());
        // GUID and scope case do not matter; a further grant on a resource in
        // the group is also accepted.
        let app = format!("{RG}/providers/Microsoft.App/containerApps/writer-1");
        let upper = RG.to_uppercase();
        let a = scoped(&[
            (MI, "ServicePrincipal", CAC, Some(upper.as_str())),
            (MI, "ServicePrincipal", CAC, Some(app.as_str())),
        ]);
        judge_with(&relaxed(&[&CAC.to_uppercase()]), &a, &none, &defs).unwrap();
        // The relaxed set still accepts the strict exact-literal grants.
        judge_with(&relaxed(&[CAC]), &with_base(&[]), &none, &defs).unwrap();
        // Only on a resource in the group, the role is not a create right.
        let a = scoped(&[(MI, "ServicePrincipal", CAC, Some(app.as_str()))]);
        assert_eq!(
            judge_with(&relaxed(&[CAC]), &a, &none, &defs)
                .unwrap_err()
                .message,
            "the actuator holds no container app write in the boundary"
        );
        // Strict mode refuses the same grants.
        assert_eq!(
            judge_with(&boundary(), &relaxed_grants(&[]), &none, &defs)
                .unwrap_err()
                .code,
            "isolation_unproven"
        );
    }

    #[test]
    fn a_relaxed_role_refuses_outside_the_group_for_anyone_else_or_when_widened() {
        let none = scoped(&[]);
        let defs = relaxed_defs(Some("BuiltInRole"), &[]);
        let sibling = format!("{SUBSCRIPTION}/resourceGroups/elsewhere");
        let prefixed = format!("{RG}2");
        let prefixed_app = format!("{RG}-x/providers/Microsoft.App/containerApps/a");
        for scope in [
            Some(SUBSCRIPTION),
            Some(GROUP_OF_GROUPS),
            Some("/"),
            Some(sibling.as_str()),
            Some(prefixed.as_str()),
            Some(prefixed_app.as_str()),
            Some(HOST),
            Some(ENV),
            Some(""),
            None,
        ] {
            let a = relaxed_grants(&[(MI, "ServicePrincipal", CAC, scope)]);
            assert_eq!(
                judge_with(&relaxed(&[CAC]), &a, &none, &defs)
                    .unwrap_err()
                    .code,
                "isolation_unproven",
                "{scope:?}"
            );
            // An eligibility is judged the same way.
            let e = scoped(&[(MI, "ServicePrincipal", CAC, scope)]);
            assert!(
                judge_with(&relaxed(&[CAC]), &relaxed_grants(&[]), &e, &defs).is_err(),
                "{scope:?}"
            );
        }
        for (boundary, grants, defs, why) in [
            (
                relaxed(&[CAC]),
                relaxed_grants(&[(OTHER, "ServicePrincipal", CAC, Some(RG))]),
                defs.clone(),
                "another principal",
            ),
            (
                relaxed(&[CAC]),
                scoped(&[(MI, "User", CAC, Some(RG))]),
                defs.clone(),
                "not a service principal",
            ),
            (
                relaxed(&[CAC]),
                scoped(&[(MI, "ServicePrincipal", UNLISTED, Some(RG))]),
                defs.clone(),
                "an unlisted role",
            ),
            (
                relaxed(&[CAC]),
                relaxed_grants(&[]),
                relaxed_defs(None, &[]),
                "no definition type",
            ),
            (
                relaxed(&[CAC]),
                relaxed_grants(&[]),
                relaxed_defs(Some("CustomRole"), &[]),
                "a custom role",
            ),
            (
                relaxed(&[CAC]),
                relaxed_grants(&[]),
                relaxed_defs(
                    Some("BuiltInRole"),
                    &["Microsoft.Authorization/roleAssignments/write"],
                ),
                "a privileged action",
            ),
            (
                relaxed(&[CAC]),
                relaxed_grants(&[]),
                relaxed_defs(
                    Some("BuiltInRole"),
                    &["Microsoft.ManagedIdentity/userAssignedIdentities/*"],
                ),
                "identity control",
            ),
        ] {
            assert_eq!(
                judge_with(&boundary, &grants, &none, &defs)
                    .unwrap_err()
                    .code,
                "isolation_unproven",
                "{why}"
            );
        }
    }

    #[test]
    fn a_malformed_relaxed_set_refuses() {
        let owned = |roles: &[&str]| roles.iter().map(|r| r.to_string()).collect::<Vec<_>>();
        assert_eq!(
            relaxed_roles(&owned(&[&CAC.to_uppercase()])),
            Some([CAC.to_owned()].into())
        );
        for bad in [
            owned(&[]),
            owned(&[CAC, &CAC.to_uppercase()]),
            owned(&["not-a-guid"]),
            owned(&[UNLISTED]),
            owned(&[CAC, UNLISTED]),
            owned(&[WRITER]),
        ] {
            assert_eq!(relaxed_roles(&bad), None, "{bad:?}");
        }
        let none = scoped(&[]);
        let defs = relaxed_defs(Some("BuiltInRole"), &[]);
        for bad in [relaxed(&[UNLISTED]), relaxed(&["not-a-guid"])] {
            assert_eq!(
                judge_with(&bad, &relaxed_grants(&[]), &none, &defs)
                    .unwrap_err()
                    .message,
                "the relaxed actuator roles are invalid"
            );
        }
    }

    #[test]
    fn the_relaxed_set_is_bound_into_a_distinct_digest() {
        let none = scoped(&[]);
        let a = with_base(&[]);
        let strict = judge(&boundary(), &a, &none).unwrap().digest;
        let attest = judge(&attested(&[INHERITED]), &a, &none).unwrap().digest;
        let relax = judge(&relaxed(&[CAC]), &a, &none).unwrap().digest;
        let both = Boundary {
            relaxed: [CAC.to_owned()].into(),
            ..attested(&[INHERITED])
        };
        let both = judge(&both, &a, &none).unwrap().digest;
        assert_ne!(relax, strict);
        assert_ne!(relax, attest);
        assert_ne!(both, relax);
        assert_ne!(both, attest);
        // The relaxed format is pinned, domain tag included.
        assert_eq!(
            relax,
            "54c79dde0ada14a0c6ac2d68a137d1adaa162c80002fd8f0f04961354b4d800b"
        );
        assert_eq!(
            judge(&relaxed(&[&CAC.to_uppercase()]), &a, &none)
                .unwrap()
                .digest,
            relax
        );
    }

    #[test]
    fn create_proof_requires_an_unconditional_group_assignment_on_the_group_surface() {
        let upper = RG.to_uppercase();
        let child = format!("{RG}/providers/Microsoft.App/containerApps/writer-1");
        let none = scoped(&[]);
        let defs = relaxed_defs(Some("BuiltInRole"), &[]);
        for (boundary, role) in [(boundary(), WRITER), (relaxed(&[CAC]), CAC)] {
            let active = scoped(&[(MI, "ServicePrincipal", role, Some(&upper))]);
            judge_with(&boundary, &active, &none, &defs).unwrap();
            let mut conditioned: Value = serde_json::from_slice(&active).unwrap();
            conditioned["value"][0]["properties"]["condition"] = json!("false");
            let conditioned = serde_json::to_vec(&conditioned).unwrap();
            let child_only = scoped(&[(MI, "ServicePrincipal", role, Some(&child))]);
            for (assignments, eligibilities, host, why) in [
                (&conditioned, &none, &none, "conditional assignment"),
                (&child_only, &none, &none, "child assignment"),
                (&none, &active, &none, "eligible only"),
                (
                    &child_only,
                    &active,
                    &none,
                    "child assignment and group eligibility",
                ),
                (&none, &none, &active, "group grant on an unrelated surface"),
            ] {
                let result = evaluate(
                    &boundary,
                    &[
                        Surface {
                            scope: RG,
                            assignments,
                            eligibilities,
                            definitions: &defs,
                        },
                        Surface {
                            scope: HOST,
                            assignments: host,
                            eligibilities: &none,
                            definitions: &defs,
                        },
                    ],
                );
                assert!(result.is_err(), "{role}: {why}");
            }
        }
        for scope in [None, Some(""), Some(SUBSCRIPTION), Some(HOST)] {
            let a = scoped(&[(MI, "ServicePrincipal", WRITER, scope)]);
            assert!(judge(&boundary(), &a, &none).is_err(), "{scope:?}");
        }
    }

    #[test]
    fn deny_rights_are_not_positive_write_evidence() {
        let none = scoped(&[]);
        let role = "aaaaaaaa-0000-0000-0000-000000000005";
        let excluded = definitions(&[(role, &[APP_WRITE], &["Microsoft.App/containerApps/*"])]);
        let a = scoped(&[(MI, "ServicePrincipal", role, Some(RG))]);
        assert!(judge_with(&boundary(), &a, &none, &excluded).is_err());
        let foreign = scoped(&[(OTHER, "User", role, Some(RG))]);
        assert!(judge_with(&boundary(), &with_base(&[]), &foreign, &excluded).is_err());

        let grant = scoped(&[(MI, "ServicePrincipal", CAC, Some(RG))]);
        for (actions, not_actions) in [
            (CAC_ACTIONS, &[APP_WRITE][..]),
            (&[ENVIRONMENT_JOIN][..], &[][..]),
        ] {
            let defs = serde_json::to_vec(&json!({"value": [{
                "id": def_id(CAC),
                "properties": {"type": "BuiltInRole", "permissions": [
                    {"actions": actions, "notActions": not_actions}
                ]}
            }]}))
            .unwrap();
            assert!(judge_with(&relaxed(&[CAC]), &grant, &none, &defs).is_err());
        }
    }

    #[test]
    fn an_attested_principal_may_hold_privileged_grants_only_above_every_group() {
        let none = scoped(&[]);
        let upper = SUBSCRIPTION.to_uppercase();
        let widest = format!(
            "/PROVIDERS/microsoft.management/MANAGEMENTGROUPS/{}",
            "a-_().".repeat(15)
        );
        for scope in [
            SUBSCRIPTION,
            upper.as_str(),
            GROUP_OF_GROUPS,
            widest.as_str(),
            "/",
        ] {
            for (kind, eligible) in [
                ("User", false),
                ("Group", false),
                ("ServicePrincipal", false),
                ("Group", true),
            ] {
                let grant = [(INHERITED, kind, OWNER, Some(scope))];
                let (a, e) = if eligible {
                    (with_base(&[]), scoped(&grant))
                } else {
                    (with_base(&grant), none.clone())
                };
                // Unattested, an inherited Owner refuses as before.
                assert_eq!(
                    judge(&boundary(), &a, &e).unwrap_err().code,
                    "isolation_unproven",
                    "{scope} {kind}"
                );
                let proved = judge(&attested(&[&INHERITED.to_uppercase()]), &a, &e)
                    .unwrap_or_else(|error| panic!("{scope} {kind}: {}", error.message));
                assert_eq!(proved.actuator_object_id, MI);
            }
        }
    }

    #[test]
    fn an_attestation_never_covers_a_group_its_children_or_an_odd_scope() {
        let none = scoped(&[]);
        let app = format!("{RG}/providers/Microsoft.App/containerApps/x");
        let sibling = format!("{SUBSCRIPTION}/resourceGroups/elsewhere");
        let trailing = format!("{SUBSCRIPTION}/");
        let below_mg = format!("{GROUP_OF_GROUPS}/x");
        let sub = SUBSCRIPTION.rsplit('/').next().unwrap();
        let not_subscriptions = format!("/resourceGroups/{sub}");
        let too_long = format!(
            "/providers/Microsoft.Management/managementGroups/{}",
            "a".repeat(91)
        );
        for scope in [
            Some(RG),
            Some(app.as_str()),
            Some(sibling.as_str()),
            Some(HOST),
            Some(ENV),
            Some("/subscriptions/00000000-0000-0000-0000-000000000001"),
            Some("/subscriptions/not-a-guid"),
            Some(trailing.as_str()),
            Some(not_subscriptions.as_str()),
            Some(below_mg.as_str()),
            Some(too_long.as_str()),
            Some("/providers/Microsoft.Management/managementGroups/"),
            Some("/providers/Microsoft.Management/managementGroups/a b"),
            Some("/providers/Microsoft.Resources/managementGroups/x"),
            Some("/resources/Microsoft.Management/managementGroups/x"),
            Some("/providers/Microsoft.Management/resourceGroups/x"),
            Some("//"),
            Some(""),
            None,
        ] {
            let a = with_base(&[(INHERITED, "User", OWNER, scope)]);
            assert_eq!(
                judge(&attested(&[INHERITED]), &a, &none).unwrap_err().code,
                "isolation_unproven",
                "{scope:?}"
            );
        }
        // A principal the attestation does not name refuses even when its
        // grant is inherited.
        let a = with_base(&[
            (INHERITED, "User", OWNER, Some(SUBSCRIPTION)),
            (UNNAMED, "Group", OWNER, Some(GROUP_OF_GROUPS)),
        ]);
        assert_eq!(
            judge(&attested(&[INHERITED]), &a, &none).unwrap_err().code,
            "isolation_unproven"
        );
        // The actuator's own rules are unchanged: an inherited Owner refuses.
        let a = with_base(&[(MI, "ServicePrincipal", OWNER, Some(SUBSCRIPTION))]);
        assert_eq!(
            judge(&attested(&[INHERITED]), &a, &none).unwrap_err().code,
            "isolation_unproven"
        );
    }

    #[test]
    fn a_malformed_attestation_refuses() {
        let none = scoped(&[]);
        let a = with_base(&[(INHERITED, "User", OWNER, Some(SUBSCRIPTION))]);
        let mut unnamed = attested(&[INHERITED]);
        unnamed.inherited.as_mut().unwrap().attested_by = String::new();
        let mut control = attested(&[INHERITED]);
        control.inherited.as_mut().unwrap().attested_by = "a\nb".into();
        for bad in [
            attested(&[]),
            attested(&[INHERITED, "not-a-guid"]),
            attested(&[INHERITED, MI]),
            attested(&[INHERITED, &MI.to_uppercase()]),
            unnamed,
            control,
        ] {
            assert_eq!(
                judge(&bad, &a, &none).unwrap_err().code,
                "isolation_unproven",
                "{:?}",
                bad.inherited
            );
        }
    }

    #[test]
    fn the_attestation_is_bound_into_a_distinct_digest() {
        let none = scoped(&[]);
        let a = with_base(&[]);
        let strict = judge(&boundary(), &a, &none).unwrap().digest;
        let attest = judge(&attested(&[INHERITED]), &a, &none).unwrap().digest;
        assert_ne!(strict, attest);
        // The attested format is pinned, domain tag included.
        assert_eq!(
            attest,
            "1b68ab67033b01f0cbc50cdbce03f888dc605204e7caec11621094a038f0da7b"
        );
        // Principal case and order do not matter; the set and attester do.
        assert_eq!(
            judge(&attested(&[UNNAMED, &INHERITED.to_uppercase()]), &a, &none)
                .unwrap()
                .digest,
            judge(&attested(&[INHERITED, UNNAMED]), &a, &none)
                .unwrap()
                .digest
        );
        assert_ne!(
            judge(&attested(&[INHERITED, UNNAMED]), &a, &none)
                .unwrap()
                .digest,
            attest
        );
        let mut other = attested(&[INHERITED]);
        other.inherited.as_mut().unwrap().attested_by = "someone-else".into();
        assert_ne!(judge(&other, &a, &none).unwrap().digest, attest);
    }

    #[test]
    fn only_the_actuator_and_trusted_admins_may_create_or_change_grants() {
        let defs = definitions(&[]);
        let proved = run(BASE, &[], &defs).unwrap();
        assert_eq!(proved.actuator_object_id, MI);
        assert_eq!(proved.resource_group, RG.to_ascii_lowercase());
        // The digest binds the exact listings.
        let mut more = BASE.to_vec();
        more.push((ADMIN, "User", READER));
        assert_ne!(run(&more, &[], &defs).unwrap().digest, proved.digest);
    }

    #[test]
    fn managed_identity_operator_is_not_a_read_only_role() {
        let operator = "f1a07417-d97a-45cb-824c-7a7467783830";
        let defs = definitions(&[(
            operator,
            &[
                "Microsoft.ManagedIdentity/userAssignedIdentities/*/read",
                "Microsoft.ManagedIdentity/userAssignedIdentities/*/assign/action",
            ],
            &[],
        )]);
        for principal in [MI, OTHER] {
            let mut grants = BASE.to_vec();
            grants.push((principal, "ServicePrincipal", operator));
            assert_eq!(
                run(&grants, &[], &defs).unwrap_err().code,
                "isolation_unproven"
            );
        }
    }

    #[test]
    fn foreign_writers_wildcards_groups_and_eligibility_refuse() {
        let defs = definitions(&[
            (
                "bbbbbbbb-0000-0000-0000-000000000001",
                &["Microsoft.App/*"],
                &[],
            ),
            (
                "bbbbbbbb-0000-0000-0000-000000000002",
                &["*"],
                &["Microsoft.App/*/write"],
            ),
            (
                "bbbbbbbb-0000-0000-0000-000000000003",
                &["microsoft.managedidentity/userassignedidentities/*/action"],
                &[],
            ),
            (
                "bbbbbbbb-0000-0000-0000-000000000004",
                &["*"],
                &["Microsoft.App/containerApps/write"],
            ),
        ]);
        let refused = |extra: (&str, &str, &str), eligible: bool| {
            let mut grants = BASE.to_vec();
            let mut pim = Vec::new();
            if eligible {
                pim.push(extra)
            } else {
                grants.push(extra)
            }
            run(&grants, &pim, &defs).unwrap_err().code
        };
        for (extra, eligible) in [
            ((OTHER, "User", OWNER), false),
            ((OTHER, "Group", WRITER), false),
            ((OTHER, "User", WRITER), true),
            (
                (
                    OTHER,
                    "ServicePrincipal",
                    "bbbbbbbb-0000-0000-0000-000000000001",
                ),
                false,
            ),
            // NotActions excluding app writes still leave role-assignment writes.
            (
                (OTHER, "User", "bbbbbbbb-0000-0000-0000-000000000002"),
                false,
            ),
            (
                (OTHER, "User", "bbbbbbbb-0000-0000-0000-000000000003"),
                false,
            ),
            (
                (OTHER, "User", "bbbbbbbb-0000-0000-0000-000000000004"),
                false,
            ),
            // The actuator itself may not hold more than app write.
            ((MI, "ServicePrincipal", OWNER), false),
            // A role definition that was not read.
            (
                (OTHER, "User", "cccccccc-0000-0000-0000-000000000000"),
                false,
            ),
        ] {
            assert_eq!(refused(extra, eligible), "isolation_unproven", "{extra:?}");
        }
        // Removing app writes no longer suffices: `Microsoft.App/*` still
        // grants jobs/start, getAuthToken (exec) and session executions.
        let narrow = definitions(&[(
            "bbbbbbbb-0000-0000-0000-000000000005",
            &["Microsoft.App/*"],
            &[
                "Microsoft.App/containerApps/write",
                "Microsoft.App/jobs/write",
            ],
        )]);
        let mut grants = BASE.to_vec();
        grants.push((OTHER, "User", "bbbbbbbb-0000-0000-0000-000000000005"));
        assert_eq!(
            run(&grants, &[], &narrow).unwrap_err().code,
            "isolation_unproven"
        );
    }

    #[test]
    fn any_action_that_runs_code_as_the_identity_refuses() {
        // Each of these lets a holder run code as an attached identity
        // without any `*/write` (official Microsoft.App operations).
        let executing = [
            "Microsoft.App/jobs/start/action",
            "Microsoft.App/jobs/getAuthToken/action",
            "Microsoft.App/containerApps/getAuthToken/action",
            "Microsoft.App/containerApps/listSecrets/action",
            "Microsoft.App/containerApps/sourcecontrols/write",
            "Microsoft.App/managedEnvironments/daprComponents/write",
            "Microsoft.App/sessionPools/executions/action",
            "Microsoft.App/sandboxGroups/sandboxes/executeCommand/action",
            "Microsoft.App/*/action",
            "microsoft.app/JOBS/*",
            "Microsoft.*",
            "*/action",
        ];
        for (n, action) in executing.iter().enumerate() {
            let id = format!("dddddddd-0000-0000-0000-{n:012}");
            // Even a notActions that lists the action is not credited.
            let defs = definitions(&[(&id, &[action], &[action])]);
            let mut grants = BASE.to_vec();
            grants.push((OTHER, "ServicePrincipal", &id));
            assert_eq!(
                run(&grants, &[], &defs).unwrap_err().code,
                "isolation_unproven",
                "{action}"
            );
            // The actuator may not hold it either.
            let actuator =
                definitions(&[(&id, &["Microsoft.App/containerApps/write", action], &[])]);
            assert_eq!(
                run(&[(MI, "ServicePrincipal", &id)], &[], &actuator)
                    .unwrap_err()
                    .code,
                "isolation_unproven",
                "actuator {action}"
            );
        }
        // Reads, including wildcard reads, stay harmless; the actuator may
        // join the environment by exact literal.
        let defs = definitions(&[
            (
                "eeeeeeee-0000-0000-0000-000000000001",
                &["Microsoft.App/*/read", "Microsoft.Insights/*", "*/read"],
                &[],
            ),
            (
                "eeeeeeee-0000-0000-0000-000000000002",
                &[
                    "microsoft.app/containerapps/WRITE",
                    "Microsoft.App/managedEnvironments/join/action",
                    "Microsoft.App/containerApps/read",
                ],
                &[],
            ),
        ]);
        let grants = [
            (
                MI,
                "ServicePrincipal",
                "eeeeeeee-0000-0000-0000-000000000002",
            ),
            (
                OTHER,
                "ServicePrincipal",
                "eeeeeeee-0000-0000-0000-000000000001",
            ),
            (ADMIN, "User", OWNER),
        ];
        run(&grants, &[], &defs).unwrap();
        // A wildcard that covers the actuator's writes is not its literal.
        let defs = definitions(&[(
            "eeeeeeee-0000-0000-0000-000000000003",
            &["Microsoft.App/containerApps/*"],
            &[],
        )]);
        assert_eq!(
            run(
                &[(
                    MI,
                    "ServicePrincipal",
                    "eeeeeeee-0000-0000-0000-000000000003"
                )],
                &[],
                &defs
            )
            .unwrap_err()
            .code,
            "isolation_unproven"
        );
        // Join alone is no create right.
        let defs = definitions(&[(
            "eeeeeeee-0000-0000-0000-000000000004",
            &["Microsoft.App/managedEnvironments/join/action"],
            &[],
        )]);
        assert_eq!(
            run(
                &[(
                    MI,
                    "ServicePrincipal",
                    "eeeeeeee-0000-0000-0000-000000000004"
                )],
                &[],
                &defs
            )
            .unwrap_err()
            .code,
            "isolation_unproven"
        );
    }

    #[test]
    fn unreadable_paged_or_incomplete_listings_refuse() {
        let defs = definitions(&[]);
        let a = assignments(BASE);
        let e = assignments(&[]);
        let paged = br#"{"value":[],"nextLink":"https://management.azure.com/x"}"#;
        let duplicate = br#"{"value":[],"value":[]}"#;
        for (assignments, eligibilities) in [
            (&paged[..], &e[..]),
            (&a[..], &paged[..]),
            (&duplicate[..], &e[..]),
            (&b"not json"[..], &e[..]),
        ] {
            let surfaces = [Surface {
                scope: RG,
                assignments,
                eligibilities,
                definitions: &defs,
            }];
            assert_eq!(
                evaluate(&boundary(), &surfaces).unwrap_err().code,
                "isolation_unproven"
            );
        }
        // The provisioning group itself must be one of the surfaces.
        let identity = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/ids";
        let surfaces = [Surface {
            scope: identity,
            assignments: &a,
            eligibilities: &e,
            definitions: &defs,
        }];
        assert_eq!(
            evaluate(&boundary(), &surfaces).unwrap_err().code,
            "isolation_unproven"
        );
        // The actuator must actually hold app write, and cannot be trusted.
        let only_admin = assignments(&[(ADMIN, "User", OWNER)]);
        let surfaces = [Surface {
            scope: RG,
            assignments: &only_admin,
            eligibilities: &e,
            definitions: &defs,
        }];
        assert_eq!(
            evaluate(&boundary(), &surfaces).unwrap_err().code,
            "isolation_unproven"
        );
        let mut both = boundary();
        both.trusted_admins.insert(MI.into());
        let surfaces = [Surface {
            scope: RG,
            assignments: &a,
            eligibilities: &e,
            definitions: &defs,
        }];
        assert_eq!(
            evaluate(&both, &surfaces).unwrap_err().code,
            "isolation_unproven"
        );
    }

    #[test]
    fn globs_match_arm_actions_case_insensitively() {
        assert!(glob("*", "Microsoft.App/containerApps/write"));
        assert!(glob(
            "microsoft.app/*/WRITE",
            "Microsoft.App/containerApps/write"
        ));
        assert!(!glob(
            "Microsoft.App/*/read",
            "Microsoft.App/containerApps/write"
        ));
        assert!(!glob(
            "Microsoft.App/containerApps",
            "Microsoft.App/containerApps/write"
        ));
    }

    const IDENTITY: &str = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/ids/providers/Microsoft.ManagedIdentity/userAssignedIdentities/actuator";
    const WORKLOAD: &str = "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-prov/providers/Microsoft.ManagedIdentity/userAssignedIdentities/tenant-writer";

    /// Serves the listings of each scope and each definition by ID, and
    /// records every path read.
    struct Fake {
        group: Vec<u8>,
        identity: Vec<u8>,
        workload: Vec<u8>,
        host: Vec<u8>,
        environment: Vec<u8>,
        app: Option<serde_json::Value>,
        eligible: Vec<u8>,
        defs: serde_json::Value,
        read: std::cell::RefCell<Vec<(String, String)>>,
        fail: Option<&'static str>,
    }

    impl Rbac for Fake {
        fn authorization(&self, path: &str, api: &str) -> Result<Vec<u8>, String> {
            self.read.borrow_mut().push((path.into(), api.into()));
            if self.fail.is_some_and(|part| path.contains(part)) {
                return Err("http_403".into());
            }
            if let Some(scope) =
                path.strip_suffix("/providers/Microsoft.Authorization/roleAssignments")
            {
                return Ok(match scope {
                    RG => self.group.clone(),
                    IDENTITY => self.identity.clone(),
                    id if id.eq_ignore_ascii_case(WORKLOAD) => self.workload.clone(),
                    HOST => self.host.clone(),
                    ENV => self.environment.clone(),
                    other => panic!("unexpected scope {other}"),
                });
            }
            if path.ends_with("/roleEligibilityScheduleInstances") {
                return Ok(self.eligible.clone());
            }
            let found = self.defs["value"]
                .as_array()
                .unwrap()
                .iter()
                .find(|d| d["id"] == path)
                .ok_or("http_404")?;
            Ok(serde_json::to_vec(found).unwrap())
        }

        fn app(&self, id: &str) -> Result<Option<serde_json::Value>, String> {
            self.read.borrow_mut().push((id.into(), "app".into()));
            if self.fail == Some("app") {
                return Err("http_403".into());
            }
            assert_eq!(id, HOST);
            Ok(self.app.clone())
        }
    }

    fn fake(group: &[(&str, &str, &str)], identity: &[(&str, &str, &str)]) -> Fake {
        Fake {
            group: assignments(group),
            identity: assignments(identity),
            workload: assignments(&[]),
            host: assignments(&[]),
            environment: assignments(&[]),
            app: Some(json!({
                "id": HOST,
                "identity": {"type": "UserAssigned",
                    "userAssignedIdentities": {IDENTITY.to_uppercase(): {}}},
                "properties": {"environmentId": ENV}
            })),
            eligible: assignments(&[]),
            defs: serde_json::from_slice(&definitions(&[])).unwrap(),
            read: Default::default(),
            fail: None,
        }
    }

    #[test]
    fn only_the_actuators_active_operator_grant_on_the_named_identity_qualifies() {
        let mut boundary = boundary();
        boundary
            .workload_identities
            .insert(WORKLOAD.to_ascii_lowercase());
        let grant =
            |principal, role, scope| scoped(&[(principal, "ServicePrincipal", role, Some(scope))]);
        let granted = || {
            let mut reader = fake(BASE, &[]);
            reader.defs["value"].as_array_mut().unwrap().push(json!({
                "id":def_id(IDENTITY_OPERATOR), "properties":{"type":"BuiltInRole","permissions":[{
                    "actions":[
                        "Microsoft.ManagedIdentity/userAssignedIdentities/*/read",
                        "Microsoft.ManagedIdentity/userAssignedIdentities/*/assign/action",
                        "Microsoft.Authorization/*/read", "Microsoft.Insights/alertRules/*",
                        "Microsoft.Resources/subscriptions/resourceGroups/read",
                        "Microsoft.Resources/deployments/*", "Microsoft.Support/*"
                    ], "notActions":[], "dataActions":[], "condition":null
                }]}
            }));
            reader.group =
                with_base(&[(MI, "ServicePrincipal", IDENTITY_OPERATOR, Some(WORKLOAD))]);
            reader.workload = grant(MI, IDENTITY_OPERATOR, WORKLOAD);
            reader
        };
        let prove_workload = |reader: &Fake| prove(reader, &boundary, IDENTITY);
        let reader = granted();
        assert_eq!(
            prove_workload(&reader).unwrap().workload_identities,
            boundary.workload_identities
        );
        assert!(prove(&reader, &boundary, WORKLOAD).is_err());
        let mut reader = granted();
        reader.eligible = std::mem::replace(&mut reader.workload, scoped(&[]));
        assert!(prove_workload(&reader).is_err());
        for (principal, role, scope) in [
            (MI, IDENTITY_OPERATOR, RG),
            (MI, IDENTITY_OPERATOR, SUBSCRIPTION),
            (MI, IDENTITY_OPERATOR, IDENTITY),
            (OTHER, IDENTITY_OPERATOR, WORKLOAD),
            (MI, OWNER, WORKLOAD),
        ] {
            let mut reader = granted();
            reader.workload = grant(principal, role, scope);
            assert!(prove_workload(&reader).is_err());
        }
        for (field, value) in [
            ("condition", json!("conditional")),
            ("principalType", json!("Group")),
            ("delegatedManagedIdentityResourceId", json!(IDENTITY)),
        ] {
            let mut reader = granted();
            let mut listing: Value = serde_json::from_slice(&reader.workload).unwrap();
            listing["value"][0]["properties"][field] = value;
            reader.workload = serde_json::to_vec(&listing).unwrap();
            assert!(prove_workload(&reader).is_err());
        }
        let mut reader = granted();
        let role = reader.defs["value"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        role["properties"]["type"] = json!("CustomRole");
        assert!(prove_workload(&reader).is_err());
        let mut reader = granted();
        let role = reader.defs["value"]
            .as_array_mut()
            .unwrap()
            .last_mut()
            .unwrap();
        role["properties"]["permissions"][0]["actions"]
            .as_array_mut()
            .unwrap()
            .push(json!(
                "Microsoft.ManagedIdentity/userAssignedIdentities/write"
            ));
        assert!(prove_workload(&reader).is_err());
    }

    #[test]
    fn the_actuators_host_and_its_environment_are_fenced_surfaces() {
        let reader = fake(BASE, &[]);
        prove(&reader, &boundary(), IDENTITY).unwrap();
        let read = reader.read.borrow();
        for scope in [HOST, ENV] {
            assert!(
                read.iter().any(|(p, _)| p
                    == &format!("{scope}/providers/Microsoft.Authorization/roleAssignments"))
            );
        }
        drop(read);
        // A foreign exec/token grant visible only at the host or its
        // environment lets that principal run code as the actuator.
        let defs = definitions(&[(
            "ffffffff-0000-0000-0000-000000000001",
            &["Microsoft.App/containerApps/getAuthToken/action"],
            &[],
        )]);
        for at_host in [true, false] {
            let mut reader = fake(BASE, &[]);
            let grant = assignments(&[(OTHER, "User", "ffffffff-0000-0000-0000-000000000001")]);
            if at_host {
                reader.host = grant;
            } else {
                reader.environment = grant;
            }
            reader.defs = serde_json::from_slice(&defs).unwrap();
            assert_eq!(
                prove(&reader, &boundary(), IDENTITY).unwrap_err().code,
                "isolation_unproven",
                "at_host={at_host}"
            );
        }
        // An unreadable, absent, identity-less or environment-less host refuses.
        let mut reader = fake(BASE, &[]);
        reader.fail = Some("app");
        assert!(prove(&reader, &boundary(), IDENTITY).is_err());
        let mut reader = fake(BASE, &[]);
        reader.app = None;
        assert!(prove(&reader, &boundary(), IDENTITY).is_err());
        let mut reader = fake(BASE, &[]);
        reader.app.as_mut().unwrap()["identity"] = json!({"type": "UserAssigned", "userAssignedIdentities": {format!("{IDENTITY}-2"): {}}});
        assert!(prove(&reader, &boundary(), IDENTITY).is_err());
        let mut reader = fake(BASE, &[]);
        reader.app.as_mut().unwrap()["properties"] = json!({"environmentId": RG});
        assert!(prove(&reader, &boundary(), IDENTITY).is_err());
        // A boundary with no host is never read.
        let mut hostless = boundary();
        hostless.hosts.clear();
        let reader = fake(BASE, &[]);
        assert!(prove(&reader, &hostless, IDENTITY).is_err());
        assert!(reader.read.borrow().is_empty());
    }

    #[test]
    fn app_control_covers_every_non_read_microsoft_app_pattern() {
        for p in [
            "*",
            "*/action",
            "Microsoft.*",
            "microsoft.app/*",
            "Microsoft.App/jobs/start/action",
            "Microsoft.App/*/getAuthToken/action",
        ] {
            assert!(app_control(p), "{p}");
        }
        for p in [
            "*/read",
            "Microsoft.App/*/read",
            "Microsoft.Storage/*",
            "Microsoft.Insights/*",
        ] {
            assert!(!app_control(p), "{p}");
        }
    }

    #[test]
    fn a_live_read_covers_the_group_the_identity_and_each_referenced_definition() {
        let reader = fake(BASE, &[(ADMIN, "User", OWNER)]);
        let proved = prove(&reader, &boundary(), IDENTITY).unwrap();
        assert_eq!(proved.actuator_object_id, MI);
        let read = reader.read.borrow();
        let paths: Vec<&str> = read.iter().map(|(path, _)| path.as_str()).collect();
        for scope in [RG, IDENTITY] {
            assert!(paths.contains(
                &format!("{scope}/providers/Microsoft.Authorization/roleAssignments").as_str()
            ));
            assert!(
                paths.contains(
                    &format!(
                        "{scope}/providers/Microsoft.Authorization/roleEligibilityScheduleInstances"
                    )
                    .as_str()
                )
            );
        }
        // Only the definitions referenced (writer, owner, reader), once each.
        let defs = paths
            .iter()
            .filter(|p| p.contains("/roleDefinitions/"))
            .count();
        assert_eq!(defs, 3);
        assert!(
            read.iter()
                .all(|(path, api)| !path.contains('?') && !api.is_empty())
        );
        assert!(contains(
            &proved,
            &format!("{RG}/providers/Microsoft.App/containerApps/x")
        ));
        assert!(!contains(
            &proved,
            &format!("{RG}-other/providers/Microsoft.App/containerApps/x")
        ));
    }

    #[test]
    fn a_foreign_writer_on_the_identity_or_any_failed_read_refuses() {
        // Someone who can attach the actuator identity to their own compute
        // can create as it, so the identity's own surface is a boundary too.
        let reader = fake(BASE, &[(OTHER, "User", OWNER)]);
        assert_eq!(
            prove(&reader, &boundary(), IDENTITY).unwrap_err().code,
            "isolation_unproven"
        );
        for part in [
            "roleAssignments",
            "roleEligibilityScheduleInstances",
            "roleDefinitions/",
        ] {
            let mut reader = fake(BASE, &[]);
            reader.fail = Some(part);
            assert_eq!(
                prove(&reader, &boundary(), IDENTITY).unwrap_err().code,
                "isolation_unproven",
                "{part}"
            );
        }
        // A management-group definition is not read, so it refuses.
        let mut reader = fake(BASE, &[]);
        reader.group = serde_json::to_vec(&json!({"value": [{"properties": {
            "roleDefinitionId": format!("/providers/Microsoft.Management/managementGroups/mg/providers/Microsoft.Authorization/roleDefinitions/{OWNER}"),
            "principalId": ADMIN, "principalType": "User"}}]})).unwrap();
        assert_eq!(
            prove(&reader, &boundary(), IDENTITY).unwrap_err().code,
            "isolation_unproven"
        );
        // An identity outside the grammar is never read.
        let reader = fake(BASE, &[]);
        assert!(prove(&reader, &boundary(), RG).is_err());
        assert!(reader.read.borrow().is_empty());
    }
}
