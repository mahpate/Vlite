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
//! conditions are ignored (treated as granted). A paged listing, an unknown
//! role definition, a malformed principal or a group/unknown principal type
//! outside the trusted set refuses `isolation_unproven`. Only principals
//! holding a role-assignment write (trusted, by this check) can change the
//! result after the read, which is what makes the read a usable fence.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// Actions that let a principal create or replace an app in the group, run
/// code as the actuator identity, or change the grants themselves.
const PRIVILEGED: &[&str] = &[
    "Microsoft.App/containerApps/write",
    "Microsoft.App/jobs/write",
    "Microsoft.Authorization/roleAssignments/write",
    "Microsoft.Authorization/roleDefinitions/write",
    "Microsoft.Authorization/roleEligibilitySchedules/write",
    "Microsoft.Authorization/roleEligibilityScheduleRequests/write",
    "Microsoft.Authorization/roleAssignmentScheduleRequests/write",
    "Microsoft.ManagedIdentity/userAssignedIdentities/assign/action",
    "Microsoft.ManagedIdentity/userAssignedIdentities/write",
    "Microsoft.ManagedIdentity/userAssignedIdentities/federatedIdentityCredentials/write",
];
/// The only privileged action the actuator itself may hold.
const ACTUATOR_MAY: &str = "Microsoft.App/containerApps/write";

/// The operator-declared boundary (object IDs, lowercase GUIDs).
#[derive(Clone, Debug)]
pub(in super::super) struct Boundary {
    pub(in super::super) resource_group: String,
    pub(in super::super) actuator_object_id: String,
    pub(in super::super) trusted_admins: BTreeSet<String>,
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

/// A strict resource group ID, or a user-assigned identity in one.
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
                    && fixed(6, "Microsoft.ManagedIdentity")
                    && fixed(7, "userAssignedIdentities")
                    && plain(s[8], 128)
            }
            _ => false,
        }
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
}

#[derive(Deserialize)]
struct Definition {
    id: String,
    properties: DefinitionProperties,
}

#[derive(Deserialize)]
struct DefinitionProperties {
    permissions: Vec<Permission>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Permission {
    #[serde(default)]
    actions: Vec<String>,
    #[serde(default)]
    not_actions: Vec<String>,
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
    PRIVILEGED
        .iter()
        .copied()
        .filter(|action| {
            definition.properties.permissions.iter().any(|p| {
                p.actions.iter().any(|a| glob(a, action))
                    && !p.not_actions.iter().any(|n| glob(n, action))
            })
        })
        .collect()
}

/// Read-only Microsoft.Authorization GETs: `path` is a checked scope plus a
/// fixed listing suffix, or a checked role definition ID.
pub(in super::super) trait Rbac {
    fn authorization(&self, path: &str, api: &str) -> Result<Vec<u8>, String>;
}

const ASSIGNMENTS_API: &str = "2022-04-01";
const ELIGIBILITY_API: &str = "2020-10-01";

/// Whether the operator's declared boundary is well formed: a resource
/// group, a user-assigned identity, a GUID object ID and GUID admins.
pub(in super::super) fn declared(
    resource_group: &str,
    identity: &str,
    actuator_object_id: &str,
    trusted_admins: &[String],
) -> bool {
    scope(resource_group)
        && resource_group.split('/').count() == 5
        && scope(identity)
        && identity.split('/').count() == 9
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
        &boundary.actuator_object_id,
        &admins,
    ) {
        return Err(unproven("the declared isolation boundary is invalid"));
    }
    let read = |path: String, api: &str| {
        reader
            .authorization(&path, api)
            .map_err(|_| unproven("an authorization listing could not be read"))
    };
    let mut listings = Vec::new();
    for scope in [boundary.resource_group.as_str(), identity] {
        let assignments = read(
            format!("{scope}/providers/Microsoft.Authorization/roleAssignments"),
            ASSIGNMENTS_API,
        )?;
        let eligibilities = read(
            format!("{scope}/providers/Microsoft.Authorization/roleEligibilityScheduleInstances"),
            ELIGIBILITY_API,
        )?;
        listings.push((scope, assignments, eligibilities));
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
    let lower = id.to_ascii_lowercase();
    lower
        .strip_prefix(&isolated.resource_group.to_ascii_lowercase())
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
    let mut digest = b"vlite.isolation/1\0".to_vec();
    digest.extend_from_slice(group.as_bytes());
    digest.push(0);
    digest.extend_from_slice(actuator.as_bytes());
    for admin in &trusted {
        digest.push(0);
        digest.extend_from_slice(admin.as_bytes());
    }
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
            if definitions.insert(key, rights).is_some() {
                return Err(unproven("a role definition is listed twice"));
            }
        }
        let mut grants = listing::<Grant>(surface.assignments)?;
        grants.extend(listing::<Grant>(surface.eligibilities)?);
        for grant in grants {
            let p = grant.properties;
            let principal =
                guid(&p.principal_id).ok_or_else(|| unproven("a principal ID is invalid"))?;
            let rights = definition_key(&p.role_definition_id)
                .and_then(|key| definitions.get(&key))
                .ok_or_else(|| unproven("an assignment's role definition was not read"))?;
            if rights.is_empty() || trusted.contains(&principal) {
                continue;
            }
            if principal != actuator {
                return Err(unproven(
                    "an untrusted principal can create apps, act as the actuator or change grants",
                ));
            }
            if p.principal_type.as_deref() != Some("ServicePrincipal")
                || rights.iter().any(|r| *r != ACTUATOR_MAY)
            {
                return Err(unproven(
                    "the actuator holds more than container app write, or is not a service principal",
                ));
            }
            actuator_creates = true;
        }
    }
    if !actuator_creates {
        return Err(unproven(
            "the actuator holds no container app write in the boundary",
        ));
    }
    Ok(Isolated {
        resource_group: group,
        actuator_object_id: actuator,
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
        }
    }

    fn run(
        grants: &[(&str, &str, &str)],
        eligible: &[(&str, &str, &str)],
        defs: &[u8],
    ) -> Result<Isolated, ApiError> {
        let a = assignments(grants);
        let e = assignments(eligible);
        evaluate(
            &boundary(),
            &[Surface {
                scope: RG,
                assignments: &a,
                eligibilities: &e,
                definitions: defs,
            }],
        )
    }

    const BASE: &[(&str, &str, &str)] = &[
        (MI, "ServicePrincipal", WRITER),
        (ADMIN, "User", OWNER),
        (OTHER, "User", READER),
        (OTHER, "Group", READER),
    ];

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
        // A NotActions that removes every privileged action grants none.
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
        run(&grants, &[], &narrow).unwrap();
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

    /// Serves the listings of each scope and each definition by ID, and
    /// records every path read.
    struct Fake {
        group: Vec<u8>,
        identity: Vec<u8>,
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
                return Ok(if scope == RG {
                    self.group.clone()
                } else {
                    self.identity.clone()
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
    }

    fn fake(group: &[(&str, &str, &str)], identity: &[(&str, &str, &str)]) -> Fake {
        Fake {
            group: assignments(group),
            identity: assignments(identity),
            eligible: assignments(&[]),
            defs: serde_json::from_slice(&definitions(&[])).unwrap(),
            read: Default::default(),
            fail: None,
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
