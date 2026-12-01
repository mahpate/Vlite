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
use crate::server::tenant_provisioning::{NonFenceEvidence, resource_id};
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

#[cfg(test)]
mod tests {
    use super::super::tests::{binding, subject};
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
}
