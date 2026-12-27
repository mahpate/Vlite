use super::*;

const CREATE: &str = "01234567-89ab-4cde-8fab-0123456789ab";
const READER: &str = "abcdef01-2345-4678-8abc-0123456789ab";
const ACTOR: &str = "admin_token";
const PATH: &str = "/v1/admin/tenant-deployments";
pub(super) const DEPLOYMENT: &str = "paired";

fn slot(principal: &str) -> Value {
    slot_for(principal, CREATE, DEPLOYMENT)
}

fn slot_for(principal: &str, key: &str, deployment: &str) -> Value {
    let op = Operations::operation_id(principal, key);
    let mut writer = request_for(principal, key, |p| {
        bound_installer(p, &op);
        installer_share(p, deployment, "account", deployment, false);
        let body = &mut p["resources"][0]["body"];
        body["name"] = json!(aca::bound_app_name(&op, "writer").unwrap());
        body["properties"]["configuration"]["ingress"] =
            json!({"external":false,"targetPort":8080,"transport":"http","allowInsecure":false});
        body["properties"]["template"]["containers"][0]["args"]
            .as_array_mut()
            .unwrap()
            .push(json!("--archive-before-ack"));
    });
    let target = &mut writer["request"]["archive_target"];
    target["deployment_id"] = json!(deployment);
    target["prefix"] = json!(format!("tenants/{deployment}/"));
    target["control_projection"]["prefix"] = target["prefix"].clone();
    json!({
        "principal":principal, "writer":writer,
        "reader":{
            "request_id":READER, "identity":{
                "resource_id":"/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a",
                "client_id":"11111111-2222-4333-8444-55555555abcd"
            },
            "environment_default_domain":DOMAIN,
            "min_replicas":1, "max_replicas":3, "capacity_bytes":1073741824
        }
    })
}

pub(super) fn configure(d: &mut Deployments) {
    let dir = tempfile::tempdir().unwrap();
    d.dedicated_aca_profiles = dedicated_config(dir.path(), json!([slot(ACTOR)]), json!({}))
        .unwrap()
        .dedicated_aca_profiles;
}

pub(super) async fn issue(rest: &Fixture) -> String {
    let caps = rest.call("GET", "/v1/capabilities", None).await.1;
    let offered = &caps["dedicated_aca_profiles"][0];
    let input = json!({"dedicated_profile":offered["profile_id"],"name":"Fabrikam"});
    let (code, body) = rest.call("POST", PATH, Some(input)).await;
    assert_eq!(code, StatusCode::ACCEPTED, "{}", body["error"]);
    assert_eq!(body["operation"]["desired"]["max_vectors"], 1000);
    assert_eq!(body["operation"]["operation_id"], offered["operation_id"]);
    assert_eq!(body["operation"]["dedicated_aca"]["reader_recorded"], false);
    assert!(body.get("reader_trust").is_none());
    offered["operation_id"].as_str().unwrap().to_owned()
}

pub(super) fn verify_reader(
    d: &Deployments,
    rest: &Fixture,
    rt: &tokio::runtime::Runtime,
    intent: &Intent,
    pending_watch: bootstrap_writer::PublicationWatch,
    renew_pending: impl FnOnce(),
) {
    let op = &intent.operation_id;
    let reader = Operations::operation_id(ACTOR, READER);
    let path = format!("/v1/admin/tenant-deployment-operations/{op}");
    let post = |suffix: &str, body: Value| {
        rt.block_on(rest.call("POST", &format!("{path}/{suffix}"), Some(body)))
    };
    let input = slot(ACTOR)["reader"].clone();
    let mut other = input.clone();
    other["max_replicas"] = json!(2);
    assert_eq!(post("reader-plan", other).0, StatusCode::CONFLICT);
    let (code, result) = post("reader-plan", input.clone());
    assert_eq!(code, StatusCode::OK, "{}", result["error"]);
    let plan = &result["reader_plan"];
    let submission = plan["submission"].clone();
    let submit = || {
        rt.block_on(rest.call(
            "POST",
            &format!("{PATH}/{}/readers", intent.tenant_id),
            Some(submission.clone()),
        ))
    };
    assert_eq!(submit().0, StatusCode::CONFLICT);
    assert!(d.ops.read_intent(&reader).unwrap().is_none());
    let log = rest.service.admin.audit_log.as_deref();
    let before = d.objects.read().unwrap().1;
    // Fail the durable audit after the reader intent lands. A new controller
    // must finish the audit, not repeat the writer request or accept a new plan.
    let blocked = tempfile::tempdir().unwrap();
    std::fs::File::create(blocked.path().join("audit.jsonl"))
        .unwrap()
        .set_len(16 * 1024 * 1024)
        .unwrap();
    std::fs::create_dir(blocked.path().join("audit.1.jsonl")).unwrap();
    let failed_log = audit::Log::open(blocked.path()).unwrap();
    let mut watch = pending_watch;
    assert!(watch.poll(d, Some(&failed_log)).is_err());
    let retained = d.ops.load(&reader).unwrap().intent;
    assert_eq!(
        rt.block_on(rest.status(op))["dedicated_aca"]["reader_recorded"],
        false
    );
    assert_eq!(submit().0, StatusCode::CONFLICT);
    for _ in 0..2 {
        let mut watch = bootstrap_writer::PublicationWatch::default();
        watch.poll(d, log).unwrap();
        let status = rt.block_on(rest.status(op));
        assert_eq!(status["dedicated_aca"]["reader_recorded"], true);
        assert_eq!(status["observed"]["routed"], false);
        let loaded = d.ops.load(&reader).unwrap();
        assert_eq!(loaded.intent, retained);
        assert_eq!(loaded.intent.tenant_id, intent.tenant_id);
        assert_eq!(json!(loaded.intent.payload), submission["request"]);
        assert!(d.ops.journal(&reader).unwrap().steps.is_empty());
        assert!(
            archive_target::for_reader(&d.ops, &loaded.intent)
                .unwrap()
                .approval
                .is_none()
        );
    }
    let events = log.unwrap().tail(100).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event["event"] == "tenant_deployment_accepted"
                && event["operation_id"] == reader
                && event["create_operation_id"] == *op)
            .count(),
        1
    );
    let (code, replay) = submit();
    assert_eq!(code, StatusCode::ACCEPTED);
    assert_eq!(replay["duplicate"], true);
    // The live renewal worker is stopped in this fixture. Approval needs
    // its own current witness, not the one from the earlier HTTPS probe.
    renew_pending();
    let (code, approved) = post(
        "approve-readers",
        json!({
            "reader":input,"reader_operation_id":reader,
            "writer_projection_sha256":plan["expected_writer_projection"]["projection_sha256"],
            "approval_draft":plan["approval_draft"],
        }),
    );
    assert_eq!(code, StatusCode::OK, "{}", approved["error"]["code"]);
    assert_eq!(approved["reader_approval"]["reader_operation_id"], reader);
    let profile = &d.dedicated_profiles(ACTOR)[0]["profile_id"];
    let (code, replay) = rt.block_on(rest.call(
        "POST",
        PATH,
        Some(json!({"dedicated_profile":profile,"name":"Fabrikam"})),
    ));
    assert_eq!(code, StatusCode::ACCEPTED, "{}", replay["error"]["code"]);
    assert_eq!(replay["duplicate"], true);
    assert_eq!(replay["operation"], rt.block_on(rest.status(op)));
    assert_eq!(
        replay["operation"]["dedicated_aca"]["reader_recorded"],
        true
    );
    assert_eq!(d.objects.read().unwrap().1, before);
    assert!(d.ops.journal(&reader).unwrap().steps.is_empty());
}

#[test]
fn dedicated_profiles_require_bound_encrypted_apps_and_independent_workloads() {
    let root = tempfile::tempdir().unwrap();
    let valid = slot(ACTOR);
    let read = |slots| dedicated_config(root.path(), slots, json!({}));
    read(json!([valid])).unwrap();
    assert!(read(json!([valid, valid])).is_err());
    let mut invalid_projection = valid.clone();
    let target = &mut invalid_projection["writer"]["request"]["archive_target"];
    target["deployment_id"] = json!("tenant_a");
    target["prefix"] = json!("tenants/tenant_a/");
    target["control_projection"]["prefix"] = target["prefix"].clone();
    assert!(read(json!([invalid_projection])).is_err());
    for (path, value) in [
        ("/principal", json!("read_only_token")),
        ("/writer/idempotency_key", json!(READER)),
        ("/writer/request/max_vectors", json!(9007199254740992_u64)),
        (
            "/writer/request/archive_target/prefix",
            json!("tenants/other/"),
        ),
        (
            "/writer/request/archive_target/control_projection",
            Value::Null,
        ),
        ("/writer/contents/0", json!("{}")),
        ("/reader/request_id", json!(CREATE)),
        ("/reader/request_id", json!(READER.to_uppercase())),
        (
            "/reader/identity/resource_id",
            json!(linked(1).writer_identities[0].resource_id.to_uppercase()),
        ),
        (
            "/reader/identity/client_id",
            json!(linked(1).writer_identities[0].client_id),
        ),
        (
            "/reader/identity/client_id",
            json!("00000000-0000-0000-0000-000000000000"),
        ),
        (
            "/reader/environment_default_domain",
            json!("a.eastus.azurecontainerapps.io"),
        ),
        ("/reader/min_replicas", json!(0)),
        ("/reader/max_replicas", json!(17)),
        ("/reader/capacity_bytes", json!(1073741825_u64)),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(read(json!([bad])).is_err(), "{path}");
    }
    let mut unsafe_writer = valid.clone();
    let mut profile: Value =
        serde_json::from_str(valid["writer"]["contents"][0].as_str().unwrap()).unwrap();
    profile["resources"][0]["body"]["properties"]["template"]["containers"][0]["args"]
        .as_array_mut()
        .unwrap()
        .pop();
    unsafe_writer["writer"]["contents"][0] = json!(profile.to_string());
    unsafe_writer["writer"]["request"]["writer_profile"] = json!(sha(&profile.to_string()));
    assert!(read(json!([unsafe_writer])).is_err());
    for missing in [
        json!({"ready":"installed"}),
        json!({"auto_seed_installer":false}),
        json!({"watch_writer_pending":false}),
    ] {
        assert!(dedicated_config(root.path(), json!([valid]), missing).is_err());
    }
}

#[tokio::test]
async fn invalid_create_identifies_the_field_in_the_selected_request_format() {
    let rest = fixture_with(false, Some(TOKEN));
    for (request, field) in [
        (json!({"idempotency_key":CREATE}), "request"),
        (json!({"dedicated_profile":"a".repeat(64)}), "name"),
    ] {
        let (status, value) = rest.call("POST", PATH, Some(request)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(value["error"]["code"], "invalid_json");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap()
                .contains(&format!("`{field}`")),
            "{value}"
        );
    }
}

#[test]
fn temporary_reader_plan_read_failure_is_not_a_permanent_binding_error() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let (mut d, _, _) = pending_controller(&rest, dir.path());
    configure(Arc::get_mut(&mut d).unwrap());
    let log = audit::Log::open(dir.path()).unwrap();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    let (intent, pending) = prepare_pending(&mut rest, &d, &log, &mut watch, DEPLOYMENT);
    let op = &intent.operation_id;
    install_decision(dir.path(), op, "pending", &pending);
    rest.memory
        .fault(Op::Get, &d.ops.name(op, "intent.json"), Fault::Before, 0, 1);
    let reader = serde_json::from_value(slot(ACTOR)["reader"].take()).unwrap();
    let error = bootstrap_writer::verified_reader_plan(&d, op, ACTOR, reader, true).unwrap_err();
    assert_eq!(error.code, "operation_store_unavailable");
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(bootstrap_writer::Renewal::poll(&d, op).unwrap().is_some());
}

#[test]
fn uncertain_writer_delivery_waits_without_recording_or_repeating_the_probe() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let mut controller = with_pending_watch(open(&rest.memory, dir.path()));
    configure(&mut controller);
    let d = Arc::new(controller);
    let (intent, _) = issue_running(&mut rest, d.clone(), DEPLOYMENT);
    let op = &intent.operation_id;
    let reader = Operations::operation_id(ACTOR, READER);
    // An intent can outlive the sender without a successful ARM response.
    let marker = d.ops.name(op, "successor-delivery.json");
    assert!(d.ops.create(&marker, b"{}").unwrap());
    let log = rest.service.admin.audit_log.as_deref();
    let mut watch = bootstrap_writer::PublicationWatch::default();
    assert_eq!(
        watch.poll(&d, log).unwrap_err().code,
        "ready_successor_unbound"
    );
    watch.poll(&d, log).unwrap();
    assert!(d.ops.read_intent(&reader).unwrap().is_none());
    drop(d);
    let mut changed = slot(ACTOR);
    changed["reader"]["environment_default_domain"] = json!("other.westus2.azurecontainerapps.io");
    let mut d = with_pending_watch(open(&rest.memory, dir.path()));
    d.dedicated_aca_profiles = dedicated_config(dir.path(), json!([changed]), json!({}))
        .unwrap()
        .dedicated_aca_profiles;
    let mut watch = bootstrap_writer::PublicationWatch::default();
    assert_eq!(watch.poll(&d, log).unwrap_err().code, "reader_plan_unbound");
    watch.poll(&d, log).unwrap();
    assert!(d.ops.read_intent(&reader).unwrap().is_none());
    assert_eq!(d.ops.journal(op).unwrap().steps.len(), 1);
}

#[test]
fn dedicated_reader_key_stays_reserved_after_removing_or_replacing_the_slot() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let mut first = with_pending_watch(open(&rest.memory, dir.path()));
    configure(&mut first);
    let (create, _) = issue_running(&mut rest, Arc::new(first), DEPLOYMENT);
    rest.app = Router::new();
    let admin = dir.path().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let second_key = "12234567-89ab-4cde-8fab-0123456789ab";
    let other = slot_for(ACTOR, second_key, "other-slot");
    let reader = Operations::operation_id(ACTOR, READER);
    for slots in [json!([]), json!([other])] {
        let mut controller = with_pending_watch(open(&rest.memory, dir.path()));
        controller.dedicated_aca_profiles = dedicated_config(dir.path(), slots, json!({}))
            .unwrap()
            .dedicated_aca_profiles;
        let d = Arc::new(controller);
        rest.app = crate::server::configured_routes(
            rest.service.clone().with_tenant_deployments(d.clone()),
        );
        let caps = rt.block_on(rest.call("GET", "/v1/capabilities", None)).1;
        let (path, body) = if d.dedicated_aca_profiles.is_empty() {
            (
                format!("{PATH}/{}/readers", create.tenant_id),
                json!({
                    "idempotency_key":READER,"request":{"kind":"set_readers","tenant_id":create.tenant_id,
                    "fleet":{"state":"absent"}}
                }),
            )
        } else {
            (
                PATH.to_owned(),
                json!({
                    "dedicated_profile":caps["dedicated_aca_profiles"][0]["profile_id"],"name":"Other"
                }),
            )
        };
        let (status, response) = rt.block_on(rest.call("POST", &path, Some(body)));
        assert_eq!(status, StatusCode::CONFLICT, "{}", response["error"]);
        assert_eq!(response["error"]["code"], "operation_request_conflict");
        assert!(d.ops.read_intent(&reader).unwrap().is_none());
        assert!(
            d.ops
                .read_intent(&Operations::operation_id(ACTOR, second_key))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            rt.block_on(rest.status(&create.operation_id))["dedicated_aca"]["reader_recorded"],
            false
        );
        rest.app = Router::new();
    }
}

fn create_pair(d: &Deployments) -> Result<Accepted, ApiError> {
    let input = serde_json::from_value(json!({
        "dedicated_profile": d.dedicated_profiles(ACTOR)[0]["profile_id"],
        "name":"Fabrikam"
    }))
    .unwrap();
    accept(
        d,
        ACTOR,
        Kind::Create,
        None,
        d.dedicated_submission(ACTOR, input)?,
        NOW,
    )
}

#[test]
fn a_dedicated_pair_reserves_both_uuids_across_principals_but_not_ordinary_keys() {
    let other = format!("user:{}", "b".repeat(32));
    let ordinary = |d: &Deployments, principal: &str, key: &str| {
        let request = serde_json::from_value(create_request(key, "ordinary")).unwrap();
        accept(d, principal, Kind::Create, None, request, NOW)
    };
    for key in [CREATE, READER] {
        for dedicated_first in [false, true] {
            let dir = seed_tests::private_dir();
            let rest = fixture_with(false, Some(TOKEN));
            let mut d = with_pending_watch(open(&rest.memory, dir.path()));
            configure(&mut d);
            let other_controller = rest.deployments();
            if dedicated_first {
                let created = create_pair(&d).unwrap();
                assert_eq!(
                    ordinary(&other_controller, &other, key).unwrap_err().code,
                    "operation_request_conflict"
                );
                assert_eq!(create_pair(&d).unwrap().intent, created.intent);
                assert!(
                    d.ops
                        .read_intent(&Operations::operation_id(&other, key))
                        .unwrap()
                        .is_none()
                );
            } else {
                ordinary(&other_controller, &other, key).unwrap();
                let before = rest.memory.names();
                assert_eq!(
                    create_pair(&d).unwrap_err().code,
                    "operation_request_conflict"
                );
                assert_eq!(rest.memory.names(), before);
                // Ordinary operations retain the principal-scoped contract.
                ordinary(&other_controller, ACTOR, key).unwrap();
            }
        }
    }
}

#[test]
fn ordinary_replay_survives_a_later_catalog_claim_on_either_uuid() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for key in [CREATE, READER] {
        let mut rest = fixture();
        let request = create_request(key, "ordinary");
        let (code, first) = rt.block_on(rest.call("POST", PATH, Some(request.clone())));
        assert_eq!(code, StatusCode::ACCEPTED);
        let mut d = rest.deployments();
        let dir = seed_tests::private_dir();
        let other = slot(&format!("user:{}", "b".repeat(32)));
        d.dedicated_aca_profiles = dedicated_config(dir.path(), json!([other]), json!({}))
            .unwrap()
            .dedicated_aca_profiles;
        rest.app = crate::server::configured_routes(
            rest.service.clone().with_tenant_deployments(Arc::new(d)),
        );
        let (code, replay) = rt.block_on(rest.call("POST", PATH, Some(request)));
        assert_eq!(code, StatusCode::ACCEPTED, "{replay}");
        assert_eq!(replay["duplicate"], true);
        assert_eq!(replay["operation"], first["operation"]);
        assert_eq!(
            rt.block_on(rest.call("POST", PATH, Some(create_request(key, "different"))))
                .0,
            StatusCode::CONFLICT
        );
    }
}

#[test]
fn a_racing_uuid_claim_cannot_partially_accept_a_dedicated_create() {
    for key in [CREATE, READER] {
        let dir = seed_tests::private_dir();
        let rest = fixture_with(false, Some(TOKEN));
        let mut d = with_pending_watch(open(&rest.memory, dir.path()));
        configure(&mut d);
        let racer = rest.deployments();
        let other = format!("user:{}", "b".repeat(32));
        let winner = Operations::operation_id(&other, key);
        rest.memory.hook(Op::Put, "/request-owners/", move || {
            let request = serde_json::from_value(create_request(key, "ordinary")).unwrap();
            accept(&racer, &other, Kind::Create, None, request, NOW).unwrap();
        });
        let before = d.objects.read().unwrap().1;
        assert_eq!(
            create_pair(&d).unwrap_err().code,
            "operation_request_conflict"
        );
        assert!(d.ops.read_intent(&winner).unwrap().is_some());
        for id in [CREATE, READER] {
            assert!(
                d.ops
                    .read_intent(&Operations::operation_id(ACTOR, id))
                    .unwrap()
                    .is_none()
            );
        }
        assert_eq!(d.objects.read().unwrap().1, before);
    }
}

#[test]
fn partial_and_unacknowledged_pair_claims_resume_only_the_same_create() {
    for (skip, failure) in [(0, Fault::After), (1, Fault::After), (1, Fault::Before)] {
        let dir = seed_tests::private_dir();
        let rest = fixture_with(false, Some(TOKEN));
        let mut d = with_pending_watch(open(&rest.memory, dir.path()));
        configure(&mut d);
        rest.memory
            .fault(Op::Put, "/request-owners/", failure, skip, 1);
        let first = create_pair(&d);
        let created = if failure == Fault::Before {
            assert_eq!(first.unwrap_err().code, "operation_indeterminate");
            let op = Operations::operation_id(ACTOR, CREATE);
            assert!(d.ops.read_intent(&op).unwrap().is_none());
            let input = serde_json::from_value(json!({
                "dedicated_profile": d.dedicated_profiles(ACTOR)[0]["profile_id"],
                "name":"Changed"
            }))
            .unwrap();
            assert_eq!(
                accept(
                    &d,
                    ACTOR,
                    Kind::Create,
                    None,
                    d.dedicated_submission(ACTOR, input).unwrap(),
                    NOW
                )
                .unwrap_err()
                .code,
                "operation_request_conflict"
            );
            create_pair(&d).unwrap()
        } else {
            first.unwrap()
        };
        assert!(!created.duplicate);
        let retry = create_pair(&d).unwrap();
        assert!(retry.duplicate);
        assert_eq!(retry.intent, created.intent);
        assert!(
            d.ops
                .read_intent(&Operations::operation_id(ACTOR, READER))
                .unwrap()
                .is_none()
        );
    }
}

#[test]
fn replay_checks_the_retained_request_and_not_only_its_claimed_digest() {
    let dir = seed_tests::private_dir();
    let rest = fixture_with(false, Some(TOKEN));
    let mut d = with_pending_watch(open(&rest.memory, dir.path()));
    configure(&mut d);
    let original = create_pair(&d).unwrap().intent;
    let path = d.ops.name(&original.operation_id, "intent.json");
    for field in ["/payload/name", "/idempotency_key_digest", "/contents/0"] {
        let mut changed = json!(original);
        *changed.pointer_mut(field).unwrap() = json!("f".repeat(64));
        rest.memory
            .set_raw(&path, &serde_json::to_vec(&changed).unwrap());
        assert_eq!(
            create_pair(&d).unwrap_err().code,
            "operation_state_invalid",
            "{field}"
        );
    }
}

#[test]
fn unrelated_reader_with_the_same_bounds_is_not_the_recorded_pair() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let mut controller = with_pending_watch(open(&rest.memory, dir.path()));
    configure(&mut controller);
    let d = Arc::new(controller);
    let (create, _) = issue_running(&mut rest, d.clone(), DEPLOYMENT);
    let wrong = Payload::SetReaders {
        tenant_id: create.tenant_id.clone(),
        fleet: Fleet::Present {
            min_replicas: 1,
            max_replicas: 3,
            read_routing: control_state::ReadRouting::WriterOnly,
            reader_profile: sha256_hex(b"other-profile"),
            scaling_rule: sha256_hex(b"other-rule"),
        },
    };
    d.ops
        .accept(
            ACTOR,
            READER,
            &wrong,
            &[b"other-profile".to_vec(), b"other-rule".to_vec()],
            NOW,
        )
        .unwrap();
    assert!(crate::server::tenant_provisioning::admin::view(&d, &create).is_err());
    let mut watch = bootstrap_writer::PublicationWatch::default();
    assert!(
        d.ops
            .create(
                &d.ops.name(&create.operation_id, "successor-delivery.json"),
                b"{}"
            )
            .unwrap()
    );
    assert!(
        watch
            .poll(&d, rest.service.admin.audit_log.as_deref())
            .is_err()
    );
}

#[test]
fn dedicated_create_is_scoped_replayable_and_reserves_one_unrouted_tenant() {
    let dir = seed_tests::private_dir();
    let mut rest = fixture_with(false, Some(TOKEN));
    let admin = dir.path().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let controller = |slot: Value| {
        let mut d = with_pending_watch(open(&rest.memory, dir.path()));
        d.dedicated_aca_profiles = dedicated_config(dir.path(), json!([slot]), json!({}))
            .unwrap()
            .dedicated_aca_profiles;
        Arc::new(d)
    };
    let slot = slot(ACTOR);
    let d = controller(slot.clone());
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(d.clone()));
    let op = Operations::operation_id(ACTOR, CREATE);
    let reader = Operations::operation_id(ACTOR, READER);
    let capabilities = rt.block_on(rest.call("GET", "/v1/capabilities", None)).1;
    let offered = &capabilities["dedicated_aca_profiles"][0];
    let id = offered["profile_id"].as_str().unwrap();
    assert!(is_hex(id, 64));
    assert_eq!(
        offered,
        &json!({
            "profile_id":id,"label":"encrypted","max_vectors":1000,"operation_id":op,
            "writer_app":aca::bound_app_name(&op,"writer").unwrap(),
            "reader_app":aca::bound_app_name(&reader,"reader").unwrap(),
            "reader_operation_id":reader,"reader":slot["reader"]
        })
    );
    assert!(!capabilities.to_string().contains(CREATE));
    let request = json!({"dedicated_profile":id,"name":"Fabrikam","max_vectors":42});
    let before = rest.memory.names();
    for bad in [
        json!({"dedicated_profile":id,"name":"other","max_vectors":1001}),
        json!({"dedicated_profile":id,"name":"other","max_vectors":0}),
        json!({"dedicated_profile":id,"name":"   "}),
        json!({"dedicated_profile":id,"name":"other","contents":[]}),
        json!({"dedicated_profile":"a".repeat(64),"name":"other"}),
        slot["writer"].clone(),
    ] {
        assert!(
            rt.block_on(rest.call("POST", PATH, Some(bad)))
                .0
                .is_client_error()
        );
    }
    assert!(
        rt.block_on(rest.call(
            "POST",
            &format!("{PATH}?reader_trust=true"),
            Some(request.clone())
        ))
        .0
        .is_client_error()
    );
    assert_eq!(rest.memory.names(), before);
    let (first, replay) = rt.block_on(async {
        tokio::join!(
            rest.call("POST", PATH, Some(request.clone())),
            rest.call("POST", PATH, Some(request.clone())),
        )
    });
    assert_eq!(first.0, StatusCode::ACCEPTED, "{}", first.1);
    assert_eq!(replay.0, StatusCode::ACCEPTED, "{}", replay.1);
    assert_ne!(first.1["duplicate"], replay.1["duplicate"]);
    let status = rt.block_on(rest.status(&op));
    assert_eq!(status, first.1["operation"]);
    assert_eq!(status, replay.1["operation"]);
    assert_eq!(status["desired"]["name"], "Fabrikam");
    assert_eq!(status["desired"]["max_vectors"], 42);
    assert_eq!(status["observed"]["routed"], false);
    assert_eq!(status["observed"]["reserved"], true);
    assert_eq!(
        status["dedicated_aca"],
        json!({
            "profile_id":id,
            "writer_app":offered["writer_app"], "reader_app":offered["reader_app"],
            "reader_operation_id":reader, "min_replicas":1,"max_replicas":3,
            "capacity_bytes":1073741824,"reader_recorded":false
        })
    );
    assert_eq!(d.ops.journal(&op).unwrap().steps.len(), 1);
    d.custody()
        .unwrap()
        .recorded_validator(&d.ops, status["tenant_id"].as_str().unwrap())
        .unwrap();
    assert!(d.ops.read_intent(&reader).unwrap().is_none());
    assert!(d.ops.delivery(&op).unwrap().is_none());
    assert!(rest.snapshot().record_for(ROUTED).is_some());
    assert_eq!(
        rest.service
            .admin
            .tenants
            .as_ref()
            .unwrap()
            .snapshot()
            .unwrap()
            .len(),
        2
    );
    for private in [CREATE, READER, "secretRef", "reader-a", "tenant-validator-"] {
        assert!(!first.1.to_string().contains(private), "{private}");
    }
    let stored =
        String::from_utf8(rest.memory.raw(&d.ops.name(&op, "intent.json")).unwrap()).unwrap();
    assert!(!stored.contains(CREATE) && !stored.contains(READER));
    let mut changed = request.clone();
    changed["name"] = json!("Other");
    let (code, conflict) = rt.block_on(rest.call("POST", PATH, Some(changed)));
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(conflict["error"]["code"], "operation_request_conflict");
    rest.app = Router::new();
    drop(d);
    let mut replacement = slot.clone();
    replacement["reader"]["max_replicas"] = json!(2);
    let d = controller(replacement);
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(d.clone()));
    let other = rt.block_on(rest.call("GET", "/v1/capabilities", None)).1["dedicated_aca_profiles"]
        [0]["profile_id"]
        .clone();
    assert_ne!(other, *id);
    let mut rebound = request.clone();
    rebound["dedicated_profile"] = other;
    assert_eq!(
        rt.block_on(rest.call("POST", PATH, Some(rebound))).0,
        StatusCode::CONFLICT
    );
    assert_eq!(rt.block_on(rest.status(&op)), status);
    rest.app = Router::new();
    drop(d);
    let other = controller(self::slot(&format!("user:{}", "a".repeat(32))));
    rest.app =
        crate::server::configured_routes(rest.service.clone().with_tenant_deployments(other));
    assert!(
        rt.block_on(rest.call("GET", "/v1/capabilities", None))
            .1
            .get("dedicated_aca_profiles")
            .is_none()
    );
    assert!(
        rt.block_on(rest.call("POST", PATH, Some(request)))
            .0
            .is_client_error()
    );
    assert_eq!(rt.block_on(rest.status(&op)), status);
}
