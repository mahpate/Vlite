use super::probe::ArchiveReads;
use super::*;
use crate::server::tenant_provisioning::archive_target;

pub(in crate::server::tenant_provisioning) fn assert_dd009_binding_dispatch(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    attempt: &str,
    managed: bool,
) {
    let baseline = reader_inputs::with_legacy_classifier(|| {
        Binding::for_reader(ops, objects, intent, attempt, None).unwrap()
    });
    reader_inputs::RESOLVE_CALLS.set(0);
    let actual = Binding::for_reader(ops, objects, intent, attempt, None);
    if managed {
        let error = actual.unwrap_err();
        assert_eq!(error.code, "reader_enrollment_unproven");
        assert_eq!(
            error.message,
            "the strict enrollment verifier is not available"
        );
        assert_eq!(reader_inputs::RESOLVE_CALLS.get(), 0);
    } else {
        assert_eq!(actual.unwrap(), baseline);
        assert_eq!(reader_inputs::RESOLVE_CALLS.get(), 1);
    }
    assert_eq!(ops.journal(&intent.operation_id).unwrap().attempt, None);
}

pub(in crate::server::tenant_provisioning) struct Permissions<F>(pub F);
impl<F> sealed::Source for Permissions<F> {}
impl<F: Fn(&Request) -> Result<Read<EffectiveAccess>, ApiError>> EffectivePermissionSource
    for Permissions<F>
{
    fn read_effective(&self, request: &Request) -> Result<Read<EffectiveAccess>, ApiError> {
        (self.0)(request)
    }
}

pub(in crate::server::tenant_provisioning) struct FleetReads<F>(pub F);
impl<F> sealed::Source for FleetReads<F> {}
impl<F: Fn(&Request) -> Result<Read<PlatformFleet>, ApiError>> FleetReadSource for FleetReads<F> {
    fn read_fleet(&self, request: &Request) -> Result<Read<PlatformFleet>, ApiError> {
        (self.0)(request)
    }
}

pub(in crate::server::tenant_provisioning) struct ServingReads<F>(pub F);
impl<F> sealed::Source for ServingReads<F> {}
impl<F: Fn(&Request, &PlatformFleet) -> Result<Read<ServingState>, ApiError>> ServingReadSource
    for ServingReads<F>
{
    fn read_serving(
        &self,
        request: &Request,
        fleet: &PlatformFleet,
    ) -> Result<Read<ServingState>, ApiError> {
        (self.0)(request, fleet)
    }
}

pub(in crate::server::tenant_provisioning) fn recorded<T>(request: &Request, value: T) -> Read<T> {
    Read {
        request: request.clone(),
        completeness: Completeness::Complete,
        version: "recording-version-7".into(),
        remaining_lease: Duration::from_secs(60),
        value,
    }
}

const IDENTITY: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/contoso-reader";
const APP: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/contoso-reader";
const HEAD: &str = "20260101T000000Z-0123456789abcdef";

pub(in crate::server::tenant_provisioning) fn subject() -> Subject {
    Subject {
        identity: Identity {
            resource_id: IDENTITY.into(),
            client_id: "11111111-2222-4333-8444-555555555555".into(),
        },
        directory_tenant: "aaaaaaaa-1111-2222-3333-bbbbbbbbbbbb".into(),
        principal: "cccccccc-1111-2222-3333-dddddddddddd".into(),
    }
}

/// Independent effective-rights recording, not the collector's expected-rights
/// builder or a role/template serialization.
pub(in crate::server::tenant_provisioning) fn access() -> EffectiveAccess {
    let mut permissions = Vec::new();
    for container in ["sets", "coordination"] {
        for access in [Access::Read, Access::List] {
            permissions.push(Permission {
                account: "contosoarchive".into(),
                container: container.into(),
                path: "tenants/contoso/".into(),
                access,
            });
        }
    }
    permissions.push(Permission {
        account: "contosoarchive".into(),
        container: "control-coordination".into(),
        path: "tenants/contoso/control/contoso.json".into(),
        access: Access::ReadObject,
    });
    for access in [Access::Write, Access::Add, Access::Delete] {
        permissions.push(Permission {
            account: "contosoarchive".into(),
            container: "coordination".into(),
            path: "tenants/contoso/reader-pins/".into(),
            access,
        });
    }
    EffectiveAccess {
        target_generation: 1,
        subject: subject(),
        permissions,
    }
}

pub(in crate::server::tenant_provisioning) fn binding() -> Binding {
    Binding {
        tenant: "t1".into(),
        operation: "1".repeat(32),
        request_digest: "2".repeat(64),
        attempt: "attempt-1".into(),
        fence: 1,
        create_operation: "6".repeat(32),
        create_request_digest: "7".repeat(64),
        target_generation: 1,
        archive: Archive {
            tenant_id: "t1".into(),
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
            writer_identities: vec![],
            control_projection: Some(archive_target::tests::projection()),
        },
        control_object: "control/contoso.json".into(),
        identity: subject().identity,
        app: APP.into(),
        endpoint: "https://contoso-reader.internal.blue-1.westus2.azurecontainerapps.io".into(),
        config_digest: "3".repeat(64),
        delivery_generation: 1,
        staleness_bound_ms: 1_000,
        lineage: 0x1234,
        binding_generation: 3,
        epoch: Some(1),
    }
}

fn scope() -> PinScope {
    collect_scope(
        &binding(),
        &Permissions(|r: &Request| Ok(recorded(r, access()))),
    )
    .unwrap()
}

fn platform() -> PlatformFleet {
    PlatformFleet {
        target_generation: 1,
        subject: subject(),
        app: APP.into(),
        config_digest: "3".repeat(64),
        delivery_generation: 1,
        revisions: vec![Revision {
            name: "rev-7".into(),
            active: true,
            config_digest: "3".repeat(64),
        }],
        replicas: vec![("replica-0".into(), "rev-7".into())],
    }
}

pub(in crate::server::tenant_provisioning) fn serving(app: &str, revision: &str) -> ServingState {
    ServingState {
        archive: ArchiveScope {
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
        },
        target_generation: 1,
        authority: authority::Record {
            schema: "vlite.writer-authority/1".into(),
            installation_id: "install".into(),
            scope_id: "scope".into(),
            lineage: "0000000000001234".into(),
            writer_id: Some("a".repeat(32)),
            epoch: 1,
            revision: "b".repeat(32),
            phase: authority::Phase::Serving,
            base: None,
            head: Some(authority::HeadRef {
                epoch: 1,
                set_id: HEAD.into(),
                manifest_sha256: "c".repeat(64),
                index_sha256: None,
                sequence: 1,
                chain_sha256: "d".repeat(64),
            }),
            claimed_unix_ms: Some(1_000),
            binding: None,
            writer_profile: None,
            maintenance: None,
            planned: None,
        },
        replicas: vec![ReplicaStatus {
            replica: "replica-0".into(),
            app: app.into(),
            revision: revision.into(),
            set_id: HEAD.into(),
            applied_sequence: 1,
            lineage: 0x1234,
            binding_generation: 3,
            epoch: 1,
            age_ms: 100,
            bound_ms: 1_000,
            failed: false,
        }],
    }
}

fn observe(scope: &PinScope) -> Result<FleetObservation, ApiError> {
    collect_fleet(
        scope,
        APP,
        &FleetReads(|r: &Request| Ok(recorded(r, platform()))),
        &ServingReads(|r: &Request, _: &PlatformFleet| Ok(recorded(r, serving(APP, "rev-7")))),
    )
}

fn intent() -> Intent {
    Intent {
        schema: "vlite.tenant-operation/1".into(),
        operation_id: "1".repeat(32),
        principal: "admin".into(),
        idempotency_key_digest: "0".repeat(64),
        request_digest: "2".repeat(64),
        tenant_id: "t1".into(),
        payload: Payload::SetReaders {
            tenant_id: "t1".into(),
            fleet: Fleet::Present {
                min_replicas: 1,
                max_replicas: 2,
                reader_profile: "a".repeat(64),
                scaling_rule: "b".repeat(64),
                read_routing: control_state::ReadRouting::WriterOnly,
            },
        },
        contents: vec![],
        created_unix_ms: 1_000,
    }
}

#[test]
fn projection_access_does_not_require_or_allow_a_prefix_grant() {
    let mut bound = binding();
    bound.control_object = "control/projection.json".into();
    let control = bound.archive.control_projection.as_mut().unwrap();
    control.coordination_container = None;
    control.prefix = "tenants/contoso/private/".into();
    let check = |permission: Access, path: &str, container: &str| {
        let source = Permissions(|r: &Request| {
            let mut rights = access();
            let object = rights
                .permissions
                .iter_mut()
                .find(|p| p.access == Access::ReadObject)
                .unwrap();
            object.path = path.into();
            object.access = permission;
            object.container = container.into();
            Ok(recorded(r, rights))
        });
        collect_scope(&bound, &source)
    };
    let path = "tenants/contoso/private/control/projection.json";
    let container = "control-projection";
    assert!(check(Access::ReadObject, path, container).is_ok());
    assert!(check(Access::ReadObject, path, "control-coordination").is_err());
    assert!(
        check(
            Access::ReadObject,
            "tenants/contoso/private/control/other.json",
            container
        )
        .is_err()
    );
    assert!(check(Access::Read, path, container).is_err());
    assert!(check(Access::List, "tenants/contoso/private/", container).is_err());

    // The old contract required prefix reads and lists on both control containers.
    let broad = Permissions(|r: &Request| {
        let mut rights = access();
        rights
            .permissions
            .retain(|p| p.access != Access::ReadObject);
        for container in ["control-projection", "control-coordination"] {
            for access in [Access::Read, Access::List] {
                rights.permissions.push(Permission {
                    account: "contosoarchive".into(),
                    container: container.into(),
                    path: "tenants/contoso/".into(),
                    access,
                });
            }
        }
        Ok(recorded(r, rights))
    });
    assert!(collect_scope(&binding(), &broad).is_err());
}

#[test]
fn effective_rights_are_closed_world_and_exactly_scoped() {
    let edits: Vec<fn(&mut EffectiveAccess)> = vec![
        |r| r.target_generation += 1,
        |r| r.subject.identity.client_id = "eeeeeeee-1111-2222-3333-ffffffffffff".into(),
        |r| r.subject.identity.resource_id.push_str("-other"),
        |r| r.subject.principal.clear(),
        |r| r.subject.directory_tenant.clear(),
        |r| r.subject.principal = "00000000-0000-0000-0000-000000000000".into(),
        |r| r.subject.directory_tenant = "00000000-0000-0000-0000-000000000000".into(),
        |r| {
            r.permissions.pop();
        },
        |r| r.permissions.push(r.permissions[0].clone()),
        |r| r.permissions[0].account = "siblingaccount".into(),
        |r| r.permissions[0].container = "sibling".into(),
        |r| r.permissions[0].path = "tenants/".into(),
        |r| r.permissions[0].path = "tenants/contoso-other/".into(),
        |r| r.permissions[0].access = Access::Other,
        |r| r.permissions[5].path = "tenants/contoso/".into(),
        |r| r.permissions[4].container = "control-projection".into(),
        |r| {
            r.permissions.push(Permission {
                account: "contosoarchive".into(),
                container: "control-coordination".into(),
                path: "tenants/contoso/".into(),
                access: Access::List,
            })
        },
        |r| {
            r.permissions.push(Permission {
                account: "*".into(),
                container: "*".into(),
                path: "".into(),
                access: Access::Other,
            })
        },
    ];
    for edit in edits {
        let source = Permissions(|r: &Request| {
            let mut value = access();
            edit(&mut value);
            Ok(recorded(r, value))
        });
        assert!(collect_scope(&binding(), &source).is_err());
    }
    assert!(observe(&scope()).is_ok());
}

#[test]
fn permissions_reject_partial_ambiguous_expired_and_replayed_receipts() {
    for completeness in [Completeness::Partial, Completeness::Ambiguous] {
        let source = Permissions(|r: &Request| {
            let mut read = recorded(r, access());
            read.completeness = completeness;
            Ok(read)
        });
        assert!(collect_scope(&binding(), &source).is_err());
    }
    let old = Request::new(&binding()).unwrap();
    type Edit = Box<dyn Fn(&mut Read<EffectiveAccess>)>;
    let edits: Vec<Edit> = vec![
        Box::new(|r| r.remaining_lease = Duration::ZERO),
        Box::new(|r| r.version.clear()),
        Box::new(move |r| r.request = old.clone()),
        Box::new(|r| r.request.binding.attempt = "other".into()),
        Box::new(|r| r.request.binding.archive.prefix = "tenants/other/".into()),
    ];
    for edit in edits {
        let source = Permissions(|r: &Request| {
            let mut read = recorded(r, access());
            edit(&mut read);
            Ok(read)
        });
        assert!(collect_scope(&binding(), &source).is_err());
    }
}

#[test]
fn fleet_requires_exact_complete_independent_inventory() {
    let edits: Vec<fn(&mut PlatformFleet)> = vec![
        |r| r.target_generation += 1,
        |r| r.subject.principal = "eeeeeeee-1111-2222-3333-ffffffffffff".into(),
        |r| r.app.push_str("-other"),
        |r| r.config_digest = "4".repeat(64),
        |r| r.delivery_generation += 1,
        |r| r.revisions.clear(),
        |r| {
            r.revisions.push(Revision {
                name: "other".into(),
                active: true,
                config_digest: "3".repeat(64),
            })
        },
        |r| r.revisions.push(r.revisions[0].clone()),
        |r| r.revisions[0].active = false,
        |r| r.replicas.clear(),
        |r| r.replicas.push(r.replicas[0].clone()),
        |r| r.replicas.push(("other".into(), "rev-7".into())),
        |r| r.replicas[0].1 = "old-revision".into(),
    ];
    let scope = scope();
    for edit in edits {
        let platform = FleetReads(|r: &Request| {
            let mut value = platform();
            edit(&mut value);
            Ok(recorded(r, value))
        });
        assert!(
            collect_fleet(
                &scope,
                APP,
                &platform,
                &ServingReads(|r: &Request, _: &PlatformFleet| Ok(recorded(
                    r,
                    serving(APP, "rev-7")
                ))),
            )
            .is_err()
        );
    }
}

#[test]
fn an_expired_scope_or_mismatched_platform_never_starts_a_signed_read() {
    for expire in [true, false] {
        set_clock_for_test(Some(0));
        let scope = scope();
        let source = FleetReads(|r: &Request| {
            let mut value = platform();
            if expire {
                advance_clock_for_test(60_000);
            } else {
                value.config_digest = "4".repeat(64);
            }
            let mut read = recorded(r, value);
            read.remaining_lease = Duration::from_secs(120);
            Ok(read)
        });
        assert!(
            collect_fleet(
                &scope,
                APP,
                &source,
                &ServingReads(|_: &Request, _: &PlatformFleet| panic!("unexpected signed read")),
            )
            .is_err()
        );
    }
}

#[test]
fn a_probe_matches_only_the_answering_replica_and_its_current_pin() {
    use crate::server::cloud_backup::ReaderPin;
    use crate::server::{reader_apply, reader_staleness as stamp};
    use axum::http::{HeaderMap, StatusCode};

    let request = Request::new(&binding()).unwrap();
    let mut fleet = platform();
    fleet
        .replicas
        .insert(0, ("replica-1".into(), "rev-7".into()));
    let state = serving(APP, "rev-7");
    let record = state.authority;
    let pin = |id: &str, name| ReaderPin {
        set_id: HEAD.to_owned(),
        etag: "version".into(),
        pin: Pin {
            id: id.into(),
            reason: reader_apply::pin_reason(name),
            created_unix_ms: 1000,
            kind: PinKind::Operation,
        },
    };
    let current = pin("pin-0000000000000001", "replica-0");
    let retired = pin("pin-0000000000000002", "replica-0");
    let other = pin("pin-0000000000000003", "replica-1");
    let mut headers = HeaderMap::new();
    for (key, value) in [
        ("x-vlite-lineage", "0000000000001234"),
        ("x-vlite-applied-sequence", "1"),
        ("x-vlite-epoch", "1"),
        ("x-vlite-binding-generation", "3"),
        ("x-vlite-applied-age-ms", "100"),
    ] {
        headers.insert(key, value.parse().unwrap());
    }
    let answer = stamp::probe_digest(
        &request.challenge(),
        "rev-7",
        "replica-0",
        reader_apply::PinnedSet::new(HEAD, &current.pin.id),
        1000,
        &headers,
    )
    .unwrap();
    headers.insert(stamp::OBSERVATION, answer.parse().unwrap());
    let pins = [retired, other, current.clone()];
    let check =
        |req: &Request, inventory: &PlatformFleet, pins: &[ReaderPin], headers: &HeaderMap| {
            req.check_probe(
                inventory,
                &record,
                pins,
                StatusCode::OK,
                headers,
                &req.challenge(),
            )
        };
    assert_eq!(
        check(&request, &fleet, &pins, &headers).unwrap(),
        state.replicas[0]
    );
    assert!(check(&Request::new(&binding()).unwrap(), &fleet, &pins, &headers).is_err());
    assert!(check(&request, &fleet, &pins[..2], &headers).is_err());
    assert!(
        check(
            &request,
            &fleet,
            &[current.clone(), current.clone()],
            &headers
        )
        .is_err()
    );
    let mut moved = current;
    moved.set_id = "20260101T000001Z-0123456789abcdef".into();
    assert!(check(&request, &fleet, &[moved], &headers).is_err());
    assert!(
        request
            .check_probe(
                &fleet,
                &record,
                &pins,
                StatusCode::NOT_MODIFIED,
                &headers,
                &request.challenge()
            )
            .is_err()
    );
    for key in [
        stamp::OBSERVATION,
        "x-vlite-applied-age-ms",
        "x-vlite-applied-sequence",
        "x-vlite-epoch",
        "x-vlite-lineage",
        "x-vlite-binding-generation",
    ] {
        let mut edited = headers.clone();
        edited.remove(key);
        assert!(check(&request, &fleet, &pins, &edited).is_err(), "{key}");
        edited.insert(key, headers[key].clone());
        edited.append(key, headers[key].clone());
        assert!(check(&request, &fleet, &pins, &edited).is_err(), "{key}");
        edited.insert(key, "0".parse().unwrap());
        assert!(check(&request, &fleet, &pins, &edited).is_err(), "{key}");
    }
    for age in ["0100", "+100", "1001", "18446744073709551616"] {
        let mut edited = headers.clone();
        edited.insert("x-vlite-applied-age-ms", age.parse().unwrap());
        let digest = stamp::probe_digest(
            &request.challenge(),
            "rev-7",
            "replica-0",
            reader_apply::PinnedSet::new(HEAD, &pins[2].pin.id),
            1000,
            &edited,
        )
        .unwrap();
        edited.insert(stamp::OBSERVATION, digest.parse().unwrap());
        assert!(check(&request, &fleet, &pins, &edited).is_err(), "{age}");
    }
    let mut changed = request.clone();
    changed.binding.staleness_bound_ms += 1;
    assert!(check(&changed, &fleet, &pins, &headers).is_err());
    fleet.replicas[1].1 = "rev-8".into();
    assert!(check(&request, &fleet, &pins, &headers).is_err());
}

#[test]
fn probe_sweep_rejects_rewritten_pins_and_authority_even_with_identical_bytes() {
    use crate::server::{cloud_backup::fake::Memory, reader_apply, reader_staleness as stamp};
    use axum::http::{HeaderMap, StatusCode};
    let binding = binding();
    let prefix = &binding.archive.prefix;
    let store = std::sync::Arc::new(Memory::default());
    let sets = Sets::new(store.clone(), store.clone(), true, prefix.clone());
    let record = serving(APP, "rev-7").authority;
    let authority_key = format!("{prefix}authority.json");
    store.set_raw(&authority_key, &serde_json::to_vec(&record).unwrap());
    let pin = Pin {
        id: "pin-0000000000000001".into(),
        reason: reader_apply::pin_reason("replica-0"),
        created_unix_ms: 1000,
        kind: PinKind::Operation,
    };
    let pin_key = format!("{prefix}reader-pins/{HEAD}/{}.json", pin.id);
    store.set_raw(&pin_key, &serde_json::to_vec(&pin).unwrap());
    for (rewrite, delay, expect_success) in [
        (None, 900, true),
        (Some(&pin_key), 0, false),
        (Some(&authority_key), 0, false),
        (None, 901, false),
    ] {
        set_clock_for_test(Some(0));
        let request = Request::new(&binding).unwrap();
        let mut called = false;
        let result = request.probe_fleet(&platform(), &sets, |challenge| {
            called = true;
            let mut headers = HeaderMap::new();
            for (name, value) in [
                ("x-vlite-lineage", "0000000000001234"),
                ("x-vlite-applied-sequence", "1"),
                ("x-vlite-epoch", "1"),
                ("x-vlite-binding-generation", "3"),
                ("x-vlite-applied-age-ms", "100"),
            ] {
                headers.insert(name, value.parse().unwrap());
            }
            let answer = stamp::probe_digest(
                challenge,
                "rev-7",
                "replica-0",
                reader_apply::PinnedSet::new(HEAD, &pin.id),
                1000,
                &headers,
            )
            .unwrap();
            headers.insert(stamp::OBSERVATION, answer.parse().unwrap());
            if let Some(key) = rewrite {
                store.set_raw(key, &store.raw(key).unwrap());
            }
            advance_clock_for_test(delay);
            Ok((StatusCode::OK, headers))
        });
        assert!(called);
        assert_eq!(result.is_ok(), expect_success, "{rewrite:?}, {delay}");
    }
}

/// Same-prefix substitutions of the approved archive: another account, data
/// or coordination container (or none), tenant, create or target generation.
pub(in crate::server::tenant_provisioning) fn archive_substitutions(b: &Binding) -> Vec<Binding> {
    let edits: [fn(&mut Binding); 9] = [
        |b| b.archive.account.push('x'),
        |b| b.archive.container.push_str("-x"),
        |b| b.archive.coordination_container = Some("substitute".into()),
        |b| b.archive.coordination_container = None,
        |b| b.tenant.push('x'),
        |b| b.archive.tenant_id.push('x'),
        |b| b.create_operation.push('x'),
        |b| b.create_request_digest.push('x'),
        |b| b.target_generation += 1,
    ];
    edits
        .into_iter()
        .map(|edit| {
            let mut substituted = b.clone();
            edit(&mut substituted);
            assert_eq!(substituted.archive.prefix, b.archive.prefix);
            substituted
        })
        .collect()
}

const CONTROLLER: &str = "99999999-8888-4777-8666-555555555555";
const AZURITE: &str = "http://127.0.0.1:10000/devstoreaccount1";

#[test]
fn active_reads_open_only_the_approved_archive_with_the_controller_identity() {
    use crate::server::cloud_backup::{AuthMode, Target};
    let b = binding();
    assert_eq!(
        b.archive.managed_target(Some(CONTROLLER.into())),
        Target {
            account: "contosoarchive".into(),
            container: "sets".into(),
            coordination_container: Some("coordination".into()),
            prefix: "tenants/contoso/".into(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: Some(CONTROLLER.into()),
        }
    );
    assert!(ArchiveReads::connect(&b, Some("not-a-managed-identity".into())).is_err());
    let mut same = b.clone();
    same.archive.coordination_container = Some(b.archive.container.clone());
    assert!(ArchiveReads::connect(&same, None).is_err());
    assert!(ArchiveReads::loopback(&same, AZURITE, vec![7; 64]).is_err());
    let fleet = FleetReads(|r: &Request| Ok(recorded(r, platform())));
    for reads in [
        ArchiveReads::connect(&b, Some(CONTROLLER.into())).unwrap(),
        ArchiveReads::connect(&b, None).unwrap(),
        ArchiveReads::loopback(&b, AZURITE, vec![7; 64]).unwrap(),
    ] {
        assert_eq!(reads.bound(&b).unwrap().coordination().1, b.archive.prefix);
        // Collection accepts the archive and generation the source read.
        let actual = ServingReads(|r: &Request, _: &PlatformFleet| {
            let state = serving(APP, "rev-7");
            Ok(recorded(
                r,
                reads.serving((state.authority, state.replicas)),
            ))
        });
        assert!(collect_fleet(&scope(), APP, &fleet, &actual).is_ok());
    }
}

#[test]
fn active_reads_refuse_a_same_prefix_archive_or_generation_substitution() {
    let b = binding();
    for (index, substituted) in archive_substitutions(&b).iter().enumerate() {
        for (reads, request) in [
            (ArchiveReads::connect(substituted, None).unwrap(), &b),
            (
                ArchiveReads::loopback(substituted, AZURITE, vec![7; 64]).unwrap(),
                &b,
            ),
            (ArchiveReads::connect(&b, None).unwrap(), substituted),
            (
                ArchiveReads::loopback(&b, AZURITE, vec![7; 64]).unwrap(),
                substituted,
            ),
        ] {
            assert!(reads.bound(request).is_err(), "substitution {index}");
        }
    }
}

#[test]
fn loopback_reads_reach_only_azurite_at_the_approved_containers_and_prefix() {
    use std::io::{BufRead, BufReader, Write};
    let b = binding();
    for endpoint in [
        "https://127.0.0.1:10000/devstoreaccount1",
        "http://localhost:10000/devstoreaccount1",
        "http://10.0.0.1:10000/devstoreaccount1",
        "http://127.0.0.1:10000/contosoarchive",
        "http://127.0.0.1:10000/devstoreaccount1?comp=list",
    ] {
        assert!(
            ArchiveReads::loopback(&b, endpoint, vec![7; 64]).is_err(),
            "{endpoint}"
        );
    }
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/devstoreaccount1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let head: Vec<String> = BufReader::new(&stream)
            .lines()
            .map(Result::unwrap)
            .take_while(|line| !line.is_empty())
            .collect();
        (&stream)
            .write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .unwrap();
        head
    });
    let reads = ArchiveReads::loopback(&b, &endpoint, vec![7; 64]).unwrap();
    assert!(reads.bound(&b).unwrap().read_authority().unwrap().is_none());
    let head = server.join().unwrap();
    assert_eq!(
        head[0],
        "GET /devstoreaccount1/coordination/tenants/contoso/authority.json HTTP/1.1"
    );
    assert!(head.iter().any(|line| {
        line.to_ascii_lowercase()
            .starts_with("authorization: sharedkey devstoreaccount1:")
    }));
}

#[test]
fn every_reader_must_match_the_observed_checkpoint_even_when_the_set_is_unchanged() {
    let scope = scope();
    let fleet = FleetReads(|r: &Request| {
        let mut fleet = platform();
        fleet.replicas.push(("replica-1".into(), "rev-7".into()));
        Ok(recorded(r, fleet))
    });
    for (sequence, second) in [(0, 0), (2, 1), (2, 2), (2, 3)] {
        let reads = ServingReads(|r: &Request, _: &PlatformFleet| {
            let mut state = serving(APP, "rev-7");
            let head = state.authority.head.as_mut().unwrap();
            head.sequence = sequence;
            head.index_sha256 = (sequence > 0).then(|| "e".repeat(64));
            state.replicas[0].applied_sequence = sequence;
            state.replicas.push(ReplicaStatus {
                replica: "replica-1".into(),
                applied_sequence: second,
                ..state.replicas[0].clone()
            });
            Ok(recorded(r, state))
        });
        let result = collect_fleet(&scope, APP, &fleet, &reads);
        if sequence == second {
            assert_eq!(result.unwrap().replicas.len(), 2);
        } else {
            assert_eq!(result.err().unwrap().code, "reader_evidence_unproven");
        }
    }
}

#[test]
fn serving_evidence_cannot_be_a_different_head_replica_or_generation() {
    let edits: Vec<fn(&mut ServingState)> = vec![
        |r| r.archive.account.push_str("other"),
        |r| r.archive.container.push_str("-other"),
        |r| r.archive.coordination_container = None,
        |r| r.archive.prefix = "tenants/other/".into(),
        |r| r.target_generation += 1,
        |r| r.authority.phase = authority::Phase::Recovering,
        |r| r.authority.lineage = "0000000000005678".into(),
        |r| r.authority.epoch += 1,
        |r| r.authority.head = None,
        |r| {
            let head = r.authority.head.as_mut().unwrap();
            head.index_sha256 = Some("e".repeat(64));
            head.sequence += 1;
        },
        |r| r.replicas.clear(),
        |r| r.replicas.push(r.replicas[0].clone()),
        |r| r.replicas[0].replica = "other".into(),
        |r| r.replicas[0].app.push_str("-other"),
        |r| r.replicas[0].revision = "old".into(),
        |r| r.replicas[0].set_id = "20260101T000001Z-0123456789abcdef".into(),
        |r| r.replicas[0].applied_sequence += 1,
        |r| r.replicas[0].lineage += 1,
        |r| r.replicas[0].binding_generation += 1,
        |r| r.replicas[0].epoch += 1,
        |r| r.replicas[0].failed = true,
        |r| r.replicas[0].bound_ms = 0,
        |r| r.replicas[0].bound_ms = 10_000,
        |r| r.replicas[0].age_ms = 1_001,
        |r| r.replicas[0].age_ms = u64::MAX,
    ];
    let scope = scope();
    for edit in edits {
        let serving_source = ServingReads(|r: &Request, _: &PlatformFleet| {
            let mut value = serving(APP, "rev-7");
            edit(&mut value);
            Ok(recorded(r, value))
        });
        assert!(
            collect_fleet(
                &scope,
                APP,
                &FleetReads(|r: &Request| Ok(recorded(r, platform()))),
                &serving_source
            )
            .is_err()
        );
    }
}

#[test]
fn fleet_reads_reject_partial_stale_unavailable_and_replay_then_recover() {
    let scope = scope();
    for completeness in [Completeness::Partial, Completeness::Ambiguous] {
        let fleet = FleetReads(|r: &Request| {
            let mut read = recorded(r, platform());
            read.completeness = completeness;
            Ok(read)
        });
        assert!(
            collect_fleet(
                &scope,
                APP,
                &fleet,
                &ServingReads(|r: &Request, _: &PlatformFleet| Ok(recorded(
                    r,
                    serving(APP, "rev-7")
                ))),
            )
            .is_err()
        );
    }
    let old = Request::new(&binding()).unwrap();
    for replay in [false, true] {
        let state = ServingReads(|r: &Request, _: &PlatformFleet| {
            let mut read = recorded(r, serving(APP, "rev-7"));
            if replay {
                read.request = old.clone();
            } else {
                read.remaining_lease = Duration::ZERO;
            }
            Ok(read)
        });
        assert!(
            collect_fleet(
                &scope,
                APP,
                &FleetReads(|r: &Request| Ok(recorded(r, platform()))),
                &state
            )
            .is_err()
        );
    }
    assert!(
        collect_fleet(
            &scope,
            APP,
            &FleetReads(|_: &Request| Err(unavailable())),
            &ServingReads(|r: &Request, _: &PlatformFleet| Ok(recorded(r, serving(APP, "rev-7")))),
        )
        .is_err()
    );
    assert!(observe(&scope).is_ok());
}

fn collect_rechecked(
    scope: &PinScope,
    first_lease: Duration,
    serving_lease: Duration,
    recheck: impl Fn(&Request, &mut Read<PlatformFleet>),
) -> Result<FleetObservation, ApiError> {
    let first = std::cell::RefCell::new(None::<Request>);
    let phase = Cell::new(0);
    let result = collect_fleet(
        scope,
        APP,
        &FleetReads(|r: &Request| {
            let mut value = platform();
            value.revisions.push(Revision {
                name: "rev-6".into(),
                active: false,
                config_digest: "4".repeat(64),
            });
            value.replicas.push(("replica-1".into(), "rev-7".into()));
            let mut read = recorded(r, value);
            match phase.get() {
                0 => {
                    phase.set(1);
                    first.replace(Some(r.clone()));
                    read.remaining_lease = first_lease;
                }
                2 => {
                    phase.set(3);
                    let first = first.borrow();
                    let first = first.as_ref().unwrap();
                    assert_ne!(r.nonce(), first.nonce());
                    assert_eq!(r.binding, first.binding);
                    recheck(first, &mut read);
                }
                _ => panic!("unexpected platform read"),
            }
            Ok(read)
        }),
        &ServingReads(|r: &Request, _: &PlatformFleet| {
            assert_eq!(phase.replace(2), 1);
            let mut value = serving(APP, "rev-7");
            let mut replica = value.replicas[0].clone();
            replica.replica = "replica-1".into();
            value.replicas.push(replica);
            let mut read = recorded(r, value);
            read.remaining_lease = serving_lease;
            Ok(read)
        }),
    );
    assert_eq!(phase.get(), 3, "must re-read after the serving sweep");
    result
}

#[test]
fn platform_recheck_allows_reordering_but_rejects_drift_and_invalid_receipts() {
    let scope = scope();
    let lease = Duration::from_secs(60);
    let current = collect_rechecked(&scope, lease, lease, |_, read| {
        read.value.revisions.reverse();
        read.value.replicas.reverse();
    })
    .unwrap();
    current.current().unwrap();

    type Edit = fn(&Request, &mut Read<PlatformFleet>);
    let edits: &[(&str, Edit)] = &[
        ("replica replacement", |_, r| {
            r.value.replicas[0].0 = "replica-2".into()
        }),
        ("revision reassignment", |_, r| {
            r.value.replicas[0].1 = "rev-6".into()
        }),
        ("duplicate replica", |_, r| {
            r.value.replicas[1] = r.value.replicas[0].clone()
        }),
        ("inactive revision drift", |_, r| {
            r.value.revisions[1].config_digest = "5".repeat(64)
        }),
        ("duplicate revision", |_, r| {
            r.value.revisions[1] = r.value.revisions[0].clone()
        }),
        ("version drift", |_, r| r.version.push_str("-new")),
        ("blank version", |_, r| r.version = " ".into()),
        ("replay", |first, r| r.request = first.clone()),
        ("partial", |_, r| r.completeness = Completeness::Partial),
        ("subject drift", |_, r| {
            r.value.subject.principal = "eeeeeeee-1111-2222-3333-ffffffffffff".into()
        }),
        ("app drift", |_, r| r.value.app.push_str("-other")),
        ("config drift", |_, r| {
            r.value.config_digest = "5".repeat(64)
        }),
        ("delivery drift", |_, r| r.value.delivery_generation += 1),
        ("target drift", |_, r| r.value.target_generation += 1),
    ];
    for &(case, edit) in edits {
        let result = collect_rechecked(&scope, lease, lease, edit);
        assert_eq!(
            result.err().map(|e| e.code),
            Some("reader_evidence_unproven"),
            "{case}",
        );
    }
}

#[test]
fn platform_recheck_charges_elapsed_time_to_every_lease_and_original_budget() {
    let long = Duration::from_secs(60);
    let short = Duration::from_millis(10);
    for expired in ["scope", "first", "serving", "recheck", "staleness"] {
        set_clock_for_test(Some(0));
        let mut scope = scope();
        if expired == "scope" {
            scope.collected.as_mut().unwrap().lease.duration = short;
        }
        let result = collect_rechecked(
            &scope,
            if expired == "first" { short } else { long },
            if expired == "serving" { short } else { long },
            |_, read| {
                if expired == "recheck" {
                    read.remaining_lease = short;
                }
                advance_clock_for_test(if expired == "staleness" { 901 } else { 10 });
            },
        );
        let code = if expired == "staleness" {
            "replica_ineligible"
        } else {
            "reader_evidence_unproven"
        };
        assert_eq!(result.err().map(|e| e.code), Some(code), "{expired}");
    }
}

#[test]
fn proofs_are_bound_not_substitutable_and_observations_are_single_use() {
    let scope = scope();
    let edits: Vec<fn(&mut Binding)> = vec![
        |b| b.tenant = "other".into(),
        |b| b.operation = "4".repeat(32),
        |b| b.request_digest = "5".repeat(64),
        |b| b.attempt = "attempt-2".into(),
        |b| b.fence += 1,
        |b| b.target_generation += 1,
        |b| b.create_operation = "8".repeat(32),
        |b| b.create_request_digest = "9".repeat(64),
        |b| b.identity.client_id = "eeeeeeee-1111-2222-3333-ffffffffffff".into(),
        |b| b.archive.account.push_str("other"),
        |b| b.archive.prefix.push_str("other/"),
        |b| b.control_object = "control/other.json".into(),
        |b| b.delivery_generation += 1,
        |b| b.binding_generation += 1,
        |b| b.app.push_str("-other"),
    ];
    for edit in edits {
        let mut other = binding();
        edit(&mut other);
        assert!(scope.check_binding(&other).is_err());
    }
    let fence = |attempt: &str, epoch| Fence {
        attempt: attempt.into(),
        epoch,
    };
    let fleet = observe(&scope).unwrap();
    assert!(
        fleet
            .check(&scope, &intent(), &fence("attempt-2", 1))
            .is_err()
    );
    assert!(scope.check(&intent(), &fence("attempt-2", 1)).is_err());
    // The same attempt name at a later claim generation (it lost the
    // claim and took it back) is not the claim the evidence preceded.
    assert!(
        fleet
            .check(&scope, &intent(), &fence("attempt-1", 3))
            .is_err()
    );
    assert!(scope.check(&intent(), &fence("attempt-1", 3)).is_err());
    fleet
        .check(&scope, &intent(), &fence("attempt-1", 1))
        .unwrap();
    assert!(
        fleet
            .check(&scope, &intent(), &fence("attempt-1", 1))
            .is_err()
    );
    assert!(scope.check_pin_recovery().is_err());
    assert!(
        observe(&scope)
            .unwrap()
            .check(&PinScope::for_test(), &intent(), &fence("attempt-1", 1))
            .is_err()
    );
    assert!(
        collect_fleet(
            &scope,
            &format!("{APP}-other"),
            &FleetReads(|_: &Request| panic!("wrong target must not read")),
            &ServingReads(|_: &Request, _: &PlatformFleet| panic!("wrong target must not read"))
        )
        .is_err()
    );
}

#[test]
fn permission_lease_charges_the_read_and_refuses_an_unusable_clock() {
    for finish in [Some(110), Some(99), None] {
        set_clock_for_test(Some(100));
        let result = collect_scope(
            &binding(),
            &Permissions(|r: &Request| {
                set_clock_for_test(finish);
                let mut read = recorded(r, access());
                read.remaining_lease = Duration::from_millis(10);
                Ok(read)
            }),
        );
        assert_eq!(result.err().unwrap().code, "reader_evidence_unproven");
    }
    set_clock_for_test(None);
    assert!(
        collect_scope(
            &binding(),
            &Permissions(|_: &Request| panic!("must refuse before reading permissions")),
        )
        .is_err()
    );
}

#[test]
fn platform_and_serving_leases_expire_at_the_exact_boundary() {
    for expires in ["first", "serving", "recheck"] {
        set_clock_for_test(Some(0));
        let scope = scope();
        let sweep_finished = Cell::new(false);
        let collect = || {
            collect_fleet(
                &scope,
                APP,
                &FleetReads(|r: &Request| {
                    let mut read = recorded(r, platform());
                    if sweep_finished.get() {
                        if expires == "recheck" {
                            read.remaining_lease = Duration::from_millis(1);
                        }
                    } else {
                        advance_clock_for_test(7);
                        if expires == "first" {
                            read.remaining_lease = Duration::from_millis(10);
                        }
                    }
                    Ok(read)
                }),
                &ServingReads(|r: &Request, _: &PlatformFleet| {
                    sweep_finished.set(true);
                    advance_clock_for_test(2);
                    let mut read = recorded(r, serving(APP, "rev-7"));
                    if expires == "serving" {
                        read.remaining_lease = Duration::from_millis(3);
                    }
                    Ok(read)
                }),
            )
        };
        let fleet = collect().unwrap();
        advance_clock_by_for_test(Duration::from_nanos(999_999));
        fleet.current().unwrap();
        advance_clock_by_for_test(Duration::from_nanos(1));
        assert_eq!(
            fleet.current().unwrap_err().code,
            "reader_evidence_unproven"
        );
    }
}

#[test]
fn held_observations_and_permission_leases_expire_before_consumption() {
    let mut scope = scope();
    let fleet = observe(&scope).unwrap();
    advance_clock_for_test(901);
    assert!(fleet.current().is_err());
    set_clock_for_test(Some(0));
    scope.collected.as_mut().unwrap().lease.duration = Duration::ZERO;
    assert!(observe(&scope).is_err());
}
