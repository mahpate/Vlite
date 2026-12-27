//! Only the isolated control copy gets a clocked proof or a reader token.
use super::*;
use crate::server::cloud_backup::{Blob, Cond, ObjectStore, StoreError};
use crate::server::tenant_provisioning::{
    Fleet, ValidatorSigner,
    aca::evidence::{
        self, Access,
        tests::{FleetReads, Permissions, ServingReads, access, recorded},
    },
    activate_create,
    arm::{self, ReaderRequest},
    worker,
};
use std::rc::Rc;

pub(super) struct DelayedReader(Deployments, Intent);

impl DelayedReader {
    pub(super) fn check_after_growth(self, port: &Sets) {
        let Self(d, scale) = &self;
        let snapshot = d.objects.read().unwrap().0;
        assert!(
            snapshot
                .record_for(&scale.tenant_id)
                .unwrap()
                .reader
                .is_some()
        );
        check_exact(&self, port, "reader_capacity_exceeded");
    }
}

pub(super) struct Dispatched {
    sent: Value,
    controller: Arc<Deployments>,
    _dir: tempfile::TempDir,
    fork: Arc<Fork>,
    reader: Intent,
    resolved: reader_inputs::Resolved,
    signer: Rc<ValidatorSigner>,
    exact: DelayedReader,
    started: Deployments,
}

impl Dispatched {
    pub(super) fn customer_traffic(
        &self,
        create: &Intent,
        validator: &str,
        writer: &crate::server::Service,
        mount: &Path,
        sets: &Sets,
    ) -> String {
        use crate::server::{
            GatewayTrust, GatewayTrustConfig, gateway_mode, principal_envelope, serve_mode::unix_ms,
        };
        use evidence::https::fixture::Site;

        let d = &self.controller;
        let op = &create.operation_id;
        let tenant = &create.tenant_id;
        let original = d.objects.read().unwrap().0;
        let route = original.record_for(tenant).unwrap();
        assert!(route.reader.is_some());
        let delivery = d.ops.delivered(op).unwrap();
        assert_eq!(delivery.credential_id, id_of(validator));
        let mut rest = fixture_with(false, Some(TOKEN));
        rest.app = crate::server::configured_routes(
            rest.service.clone().with_tenant_deployments(d.clone()),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let quote = rt.block_on(rest.status(op));
        let grant = json!({"name":"customer","operations":["read","write","collections"],"expires_unix_ms":now()+DAY});
        for field in [
            "operation_generation",
            "lifecycle_generation",
            "receipt_digest",
        ] {
            let mut stale = quote.clone();
            stale[field] = if field == "receipt_digest" {
                json!(sha256_hex(b"another receipt"))
            } else {
                json!(quote[field].as_u64().unwrap() + 1)
            };
            let (status, result) = rt.block_on(rest.action(
                &stale,
                "issue-application-key",
                "customer",
                json!({"grant":grant}),
            ));
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(result["error"]["code"], "operation_generation_stale");
        }
        let TerminalOutcome::Succeeded { receipt } = d.ops.terminal(op).unwrap().unwrap().outcome
        else {
            panic!("expected activated writer");
        };
        let anchor = d.ops.name(
            op,
            &format!("successor-activation-{}.json", receipt.proof_digest),
        );
        let witness = self.fork.local.raw(&anchor).unwrap();
        self.fork.local.set_raw(&anchor, b"{}");
        assert!(aca::application_writer(&d.ops, &original, create, &receipt).is_err());
        self.fork.local.set_raw(&anchor, &witness);
        let issue = || {
            rt.block_on(rest.action(
                &quote,
                "issue-application-key",
                "customer",
                json!({"grant":grant}),
            ))
        };
        let (status, issued) = issue();
        assert_eq!(status, StatusCode::OK, "{}", issued["error"]);
        let first = issued["token"].as_str().unwrap();
        let id = id_of(first);
        assert_eq!(
            issued["application_key"],
            json!({"generation":1, "credential_id":id})
        );
        assert_ne!(id, delivery.credential_id);
        let published = d.objects.read().unwrap().1;
        let (status, replay) = issue();
        assert_eq!(status, StatusCode::OK);
        assert!(replay.get("token").is_none());
        assert_eq!(replay["application_key"], issued["application_key"]);
        let mut changed = grant.clone();
        changed["name"] = json!("changed");
        let (status, conflict) = rt.block_on(rest.action(
            &quote,
            "issue-application-key",
            "customer",
            json!({"grant":changed}),
        ));
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(conflict["error"]["code"], "action_request_conflict");
        // Lose just the completion write. The accepted request must not
        // consume its own publication as a new grant.
        let action = d.ops.name(
            op,
            &format!("actions/{}.json", sha256_hex(b"admin_token\0customer")),
        );
        let mut record: ActionRecord =
            Operations::parse(&self.fork.local.raw(&action).unwrap()).unwrap();
        record.result = None;
        self.fork
            .local
            .set_raw(&action, &serde_json::to_vec(&record).unwrap());
        let (status, lost) = issue();
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(lost["error"]["code"], "application_key_stale");
        assert!(lost.get("token").is_none());
        let quote = rt.block_on(rest.status(op));
        let replace =
            |old: &str, ack: bool| {
                rt.block_on(rest.action(&quote, "replace-application-key", "recover", json!({
            "grant":grant,"credential_id":old,"delivery_generation":1,"ack_irreversible":ack
        })))
            };
        assert_eq!(replace(id, false).0, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            replace(&delivery.credential_id, true).0,
            StatusCode::CONFLICT
        );
        assert_eq!(d.objects.read().unwrap().1, published);
        let (status, rotated) = replace(id, true);
        assert_eq!(status, StatusCode::OK, "{}", rotated["error"]);
        let token = rotated["token"].as_str().unwrap();
        assert_eq!(
            rotated["application_key"],
            json!({"generation":2,"credential_id":id_of(token)})
        );
        let current = d.objects.read().unwrap().0;
        assert_eq!(current.record_for(tenant), Some(route));
        assert_eq!(current.lifecycle(tenant), original.lifecycle(tenant));
        assert_eq!(d.ops.delivered(op).unwrap(), delivery);
        let grant = current.authenticate(token, now()).unwrap();
        assert_eq!(grant.tenant_id.as_ref(), Some(tenant));
        assert_eq!(grant.lineage, route.lineage);
        for secret in [first, token].map(secret_of) {
            rest.assert_nowhere(secret);
            for name in self.fork.local.names() {
                assert!(
                    !String::from_utf8_lossy(&self.fork.local.raw(&name).unwrap()).contains(secret)
                );
            }
        }

        let scratch = seed_tests::private_dir();
        let mut config: Value =
            serde_json::from_slice(&fs::read(mount.join("trust.json")).unwrap()).unwrap();
        config["public_key_bundle_file"] = json!(mount.join("public-keys.json"));
        let file = scratch.path().join("trust.json");
        fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
        let view = Arc::new(Memory::default());
        let publisher = projection::Publisher::new(
            d.objects.clone(),
            view.clone(),
            config["control_projection"]["store"]["object"]
                .as_str()
                .unwrap(),
            config["s_ctl_ms"].as_u64().unwrap(),
        )
        .unwrap();
        publisher.publish(tenant, None, unix_ms).unwrap();
        let trust = GatewayTrust::start_projection_on(
            GatewayTrustConfig::read(&file).unwrap(),
            view,
            Some(projection::ClockProof::for_test(50)),
        )
        .unwrap();
        let host = route.writer.strip_prefix("https://").unwrap();
        let site = Site::start(
            host,
            crate::server::routes(writer.clone().with_gateway_trust(&trust)),
        );
        let feed = Arc::new(control_state::Feed::new(d.objects.clone(), 10_000, 1_000).unwrap());
        feed.poll_once().unwrap();
        rest.app = gateway_mode::installer_gateway(
            feed.clone(),
            site.gateway_client(host),
            principal_envelope::tests::signer("gateway", 8),
        );
        let call =
            |key, method, path, body| rt.block_on(rest.call_as(Some(key), method, path, body));
        let path = "/v1/collections/probe/vectors/1";
        let vector = || Some(json!({"vector":[1.0,0.0]}));
        assert_eq!(call(first, "GET", path, None).0, StatusCode::UNAUTHORIZED);
        assert_eq!(
            call(validator, "PUT", path, vector()).0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            call(token, "GET", "/v1/vectors/42", None).0,
            StatusCode::FORBIDDEN
        );
        let (status, created) = call(
            token,
            "POST",
            "/v1/collections",
            Some(json!({"name":"probe", "dimensions":2})),
        );
        assert_eq!(status, StatusCode::CREATED, "{}", created["error"]);
        let head = sets.read_authority().unwrap().unwrap().record.head.unwrap();
        assert_eq!((head.epoch, head.sequence), (2, 5));
        let (status, written) = call(token, "PUT", path, vector());
        assert_eq!(status, StatusCode::NO_CONTENT, "{}", written["error"]);
        let head = sets.read_authority().unwrap().unwrap().record.head.unwrap();
        assert_eq!((head.epoch, head.sequence), (2, 6));
        for key in [token, validator] {
            let (status, read) = call(key, "GET", path, None);
            assert_eq!(status, StatusCode::OK, "{}", read["error"]);
            assert_eq!(read["vector"], json!([1.0, 0.0]));
        }
        d.objects
            .apply(
                now(),
                &control_state::Edit::Revoke(id_of(token).to_owned()),
                None,
                None,
            )
            .unwrap();
        feed.poll_once().unwrap();
        assert_eq!(call(token, "GET", path, None).0, StatusCode::UNAUTHORIZED);
        trust.stop();
        grant.qualify("probe")
    }

    pub(super) fn file(&self, name: &str) -> &[u8] {
        self.sent["properties"]["configuration"]["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap()["value"]
            .as_str()
            .unwrap()
            .as_bytes()
    }

    pub(super) fn revision(&self) -> String {
        format!(
            "{}--local",
            aca::bound_app_name(&self.reader.operation_id, "reader").unwrap()
        )
    }

    pub(super) fn resume(&self, port: &Sets) {
        let (resolved, verified) = check_exact(&self.exact, port, "reader_capacity_exceeded");
        let DelayedReader(delayed, intent) = &self.exact;
        let app = &resolved.reader.resource;
        // No key or token exists here. Custody must reject the size first,
        // even when invoked independently of the worker.
        let empty = seed_tests::private_dir();
        let directory = open(&Arc::new(Memory::default()), empty.path());
        let result = directory.custody().unwrap().reader_credentials(
            &delayed.ops,
            &delayed.objects,
            ReaderRequest {
                operation: &intent.operation_id,
                tenant: &intent.tenant_id,
                app,
                body: &resolved.profile.bodies()[app],
                files: &resolved.secrets,
                key_ref: resolved.key_secret_ref.as_deref(),
                enrollment: Some(reader_inputs::CredentialEnrollment {
                    port,
                    verified: &verified,
                }),
            },
        );
        assert_eq!(result.err().unwrap().code, "reader_capacity_exceeded");
        assert!(
            !empty
                .path()
                .join(format!("tenant-reader-token-{}.key", intent.tenant_id))
                .exists()
        );
        model_overlay(self._dir.path());
        // The identical plan that dispatched before growth still gets
        // readback, not another create or a second credential request.
        assert!(
            dispatch(
                &self.started,
                intent,
                &resolved,
                port,
                arm::ReaderAttempt::Resume { eligible: false }
            )
            .is_none()
        );
        let d = &self.controller;
        let name = self
            .fork
            .local
            .names()
            .into_iter()
            .find(|n| n.ends_with("/enrollment.json"))
            .unwrap();
        let original = d.ops.get(&name).unwrap().unwrap();
        let route = d.objects.read().unwrap().1;
        let recorded: Value = serde_json::from_slice(&original.0).unwrap();
        assert_ne!(
            recorded["authority_etag"],
            port.read_authority().unwrap().unwrap().etag
        );
        assert!(
            dispatch(
                d,
                &self.reader,
                &self.resolved,
                port,
                arm::ReaderAttempt::Resume { eligible: false }
            )
            .is_none()
        );
        assert_eq!(d.ops.get(&name).unwrap().unwrap(), original);
        assert_eq!(d.objects.read().unwrap().1, route);
    }

    pub(super) fn publish(
        &self,
        port: &Sets,
        prior: Blob,
        names: [&'static str; 2],
        services: [crate::server::Service; 2],
    ) -> DelayedReader {
        self.publish_one(port, names, services.clone(), &self.reader, &self.resolved);
        let d = &self.controller;
        let ops = &d.ops;
        let creator = &self.reader.operation_id;
        let original = reader_inputs::Materialization::of(ops, creator, &self.resolved);
        let [(generation, _), (intent, _)] = original.objects();
        let enrollment = self
            .fork
            .local
            .names()
            .into_iter()
            .find(|n| n.ends_with("/enrollment.json"))
            .unwrap();
        let witness = ops.name(creator, "reader-enrollment.json");
        let versions = || {
            [&generation, &intent, &enrollment, &witness]
                .map(|name| ops.get(name).unwrap().unwrap())
        };
        let before = versions();
        let published = d
            .objects
            .read()
            .unwrap()
            .0
            .record_for(&self.reader.tenant_id)
            .unwrap()
            .clone();
        let (scale, resolved) = self.scale(port);
        let op = &scale.operation_id;
        let binding =
            evidence::Binding::for_reader(ops, &d.objects, &scale, ATTEMPT, Some(port)).unwrap();
        let scope = evidence::collect_scope(&binding, &permissions(&resolved)).unwrap();
        let evidence = worker::ReaderEvidence {
            coordination: Some(Rc::new(port.clone())),
            scope: Some(Rc::new(scope)),
            observe: Some(Box::new(|_| panic!("no origin confirmed yet"))),
        };
        let missing = |name: &str| {
            // The original controller and all other Blob versions stay intact.
            let mut copy = Fork::snapshot(&*self.fork, &ops.prefix);
            assert!(copy.frozen.remove(name).is_some());
            let partial = Operations::new(Arc::new(copy), &ops.prefix);
            let version = d.objects.read().unwrap().1;
            let result = worker::work_readers(
                &d.objects,
                &partial,
                &worker::installer_test_proofs(),
                &evidence,
                &worker::production_arm(None, None, None),
                op,
                ATTEMPT,
                now(),
            )
            .unwrap();
            assert_eq!(
                result.error.map(|e| e.code),
                Some("reader_materialization_conflict")
            );
            assert!(partial.get(name).unwrap().is_none());
            assert_eq!(d.objects.read().unwrap().1, version);
        };
        missing(&witness);
        missing(&enrollment);
        let (object, prefix) = Deployments::names("bootstrap/", "state.json");
        let copy = Fork::snapshot(&*self.fork, "bootstrap/");
        let delayed = Deployments::new(Arc::new(copy), &object, &prefix);
        let delayed = DelayedReader(delayed, scale.clone());
        let (fit, _) = check_exact(&delayed, port, "adapter_reached");
        assert_eq!(fit.capacity_bytes, self.resolved.capacity_bytes);

        // Replay the real sequence-3 to sequence-4 transition only on a
        // private coordination copy. Never rewind the live writer's head.
        let (meta, archive_prefix) = port.coordination();
        let authority = format!("{archive_prefix}authority.json");
        let overlay = Arc::new(Fork::snapshot(&*meta, &archive_prefix));
        let current = port.read_authority().unwrap().unwrap();
        assert_eq!(overlay.frozen[&authority].etag, current.etag);
        overlay.local.set_raw(&authority, &prior.bytes);
        let mut data: Target = serde_json::from_slice(self.file("archive-target-g1")).unwrap();
        assert!(data.coordination_container.take().is_some());
        let archive = local_sets(&data).unwrap().coordination().0;
        let isolated = Sets::new(overlay.clone(), archive, false, archive_prefix);
        let mut earlier = isolated.read_authority().unwrap().unwrap();
        assert_eq!(earlier.record.head.as_ref().unwrap().sequence, 3);
        assert_ne!(prior.etag, current.etag);
        assert_ne!(earlier.record.revision, current.record.revision);
        earlier.record.head.clone_from(&current.record.head);
        earlier.record.revision.clone_from(&current.record.revision);
        assert_eq!(earlier.record, current.record);
        use crate::server::cloud_backup::fake::Op;
        let racing = worker::ReaderEvidence {
            coordination: Some(Rc::new(isolated)),
            scope: evidence.scope.clone(),
            observe: Some(Box::new(|_| panic!("no origin confirmed yet"))),
        };
        // The second control CAS withdraws the endpoint. A move at the
        // subsequent journal CAS spends the action, so use a separate copy.
        let race = |fork: &Arc<Fork>, controller: &Deployments, during_record: bool| {
            let control = Arc::downgrade(fork);
            let withdraw = object.clone();
            let record = ops.name(op, "journal.json");
            let head = overlay.clone();
            let name = authority.clone();
            let advance = move || head.local.remove(&name);
            fork.local.hook(Op::Put, &object, move || {
                let local = control.upgrade().unwrap();
                local.local.hook(Op::Put, &withdraw, move || {
                    if during_record {
                        control
                            .upgrade()
                            .unwrap()
                            .local
                            .hook(Op::Put, &record, advance);
                    } else {
                        advance();
                    }
                });
            });
            worker::exercise_reader_update(
                (&controller.objects, &controller.ops),
                &racing,
                &self.resolved,
                &resolved,
                op,
                ATTEMPT,
                during_record,
            );
            assert_eq!(
                racing
                    .coordination
                    .as_ref()
                    .unwrap()
                    .read_authority()
                    .unwrap()
                    .unwrap(),
                current
            );
        };
        let copy = Arc::new(Fork::snapshot(&*self.fork, "bootstrap/"));
        race(
            &copy,
            &Deployments::new(copy.clone(), &object, &prefix),
            true,
        );
        overlay.local.set_raw(&authority, &prior.bytes);
        race(&self.fork, d, false);
        assert_eq!(port.read_authority().unwrap().unwrap(), current);
        let change = reader_inputs::Materialization::of(ops, op, &resolved);
        let [_, (name, bytes)] = change.objects();
        let update = ops.get(&name).unwrap().unwrap();
        assert!(update.0 == bytes);
        missing(&name);
        assert!(
            ops.get(&ops.name(op, "reader-enrollment.json"))
                .unwrap()
                .is_none()
        );
        self.publish_one(port, names, services, &scale, &resolved);
        assert!(versions() == before);
        assert!(ops.get(&name).unwrap().unwrap() == update);
        assert_eq!(
            d.objects.read().unwrap().0.record_for(&scale.tenant_id),
            Some(&published)
        );
        delayed
    }

    fn scale(&self, port: &Sets) -> (Intent, reader_inputs::Resolved) {
        let d = &self.controller;
        let ops = &d.ops;
        let tenant = &self.reader.tenant_id;
        let first = ops.load(&self.reader.operation_id).unwrap();
        let prior = archive_target::for_reader(ops, &first.intent).unwrap();
        let mut approval = prior.approval.unwrap();
        let mut profile: Value =
            serde_json::from_slice(&first.contents[&approval.reader_profile]).unwrap();
        let mut rule: Value =
            serde_json::from_slice(&first.contents[&approval.scaling_rule]).unwrap();
        let bounds = &mut profile["resources"][1]["body"]["properties"]["template"]["scale"];
        bounds["minReplicas"] = json!(2);
        bounds["maxReplicas"] = json!(2);
        rule["min_replicas"] = json!(2);
        rule["max_replicas"] = json!(2);
        let contents = [profile, rule].map(|doc| serde_json::to_vec(&doc).unwrap());
        approval.reader_profile = sha256_hex(&contents[0]);
        approval.scaling_rule = sha256_hex(&contents[1]);
        let request = Payload::SetReaders {
            tenant_id: tenant.clone(),
            fleet: Fleet::Present {
                min_replicas: 2,
                max_replicas: 2,
                reader_profile: approval.reader_profile.clone(),
                scaling_rule: approval.scaling_rule.clone(),
                read_routing: control_state::ReadRouting::WriterOnly,
            },
        };
        let request_id = "abcdef01-2345-4678-8abc-0123456789ac";
        let operation = Operations::operation_id(&first.intent.principal, request_id);
        let submission = json!({
            "idempotency_key":request_id, "request":request,
            "contents":contents.map(|bytes| String::from_utf8(bytes).unwrap())
        });
        let mut rest = fixture_with(false, Some(TOKEN));
        rest.app = crate::server::configured_routes(
            rest.service.clone().with_tenant_deployments(d.clone()),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for duplicate in [false, true] {
            let (status, result) = rt.block_on(rest.call(
                "POST",
                &format!("/v1/admin/tenant-deployments/{tenant}/readers"),
                Some(submission.clone()),
            ));
            assert_eq!(status, StatusCode::ACCEPTED);
            assert_eq!(result["duplicate"], duplicate);
            assert_eq!(result["operation"]["operation_id"], operation);
        }
        let loaded = ops.load(&operation).unwrap();
        let scale = loaded.intent.clone();
        let resolve = |sets| {
            let stored = archive_target::for_reader(ops, &scale)?;
            let snapshot = d.objects.read()?.0;
            reader_inputs::dispatch_change(
                ops,
                reader_inputs::classify(&snapshot, tenant),
                &loaded,
                &stored,
                sets,
                Some(snapshot.record_for(tenant).unwrap().binding_generation),
            )
        };
        assert_eq!(
            resolve(Some(port)).err().unwrap().code,
            "reader_approval_unavailable"
        );
        let draft = archive_target::ApprovalRequest {
            deployment_id: prior.deployment_id,
            generation: prior.target_generation,
            approval,
        };
        assert!(archive_target::approve_readers(ops, &draft).unwrap().1);
        assert_eq!(
            resolve(None).err().unwrap().code,
            "reader_enrollment_unproven"
        );
        let (resolved, verified) = resolve(Some(port)).unwrap();
        assert_eq!(
            resolved.reader_create_operation.as_ref(),
            Some(&self.reader.operation_id)
        );
        assert_eq!((resolved.min_replicas, resolved.max_replicas), (2, 2));
        assert!(resolved.secrets == self.resolved.secrets);
        assert!(
            d.reader_source().unwrap()(ReaderRequest {
                operation: &scale.operation_id,
                tenant,
                app: &resolved.reader.resource,
                body: &resolved.profile.bodies()[&resolved.reader.resource],
                files: &resolved.secrets,
                key_ref: resolved.key_secret_ref.as_deref(),
                enrollment: Some(reader_inputs::CredentialEnrollment {
                    port,
                    verified: verified.as_ref().unwrap(),
                }),
            })
            .is_err()
        );
        assert!(ops.journal(&scale.operation_id).unwrap().attempt.is_none());
        (scale, resolved)
    }

    fn publish_one(
        &self,
        port: &Sets,
        names: [&'static str; 2],
        services: [crate::server::Service; 2],
        reader: &Intent,
        resolved: &reader_inputs::Resolved,
    ) {
        use crate::server::{GatewayTrust, GatewayTrustConfig, serve_mode::unix_ms};
        use evidence::{
            PlatformFleet, Request,
            https::{Transport, fixture::Site},
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tower::ServiceExt;

        let d = &self.controller;
        let tenant = &reader.tenant_id;
        let binding =
            evidence::Binding::for_reader(&d.ops, &d.objects, reader, ATTEMPT, Some(port)).unwrap();
        let mut route = d
            .objects
            .read()
            .unwrap()
            .0
            .record_for(tenant)
            .unwrap()
            .clone();
        assert!(route.reader.is_none());
        let scratch = seed_tests::private_dir();
        let keys = scratch.path().join("public-keys.json");
        fs::write(&keys, self.file("verify-g1")).unwrap();
        let mut config: Value = serde_json::from_slice(self.file("backend-trust-g1")).unwrap();
        config["public_key_bundle_file"] = json!(keys);
        let file = scratch.path().join("trust.json");
        fs::write(&file, serde_json::to_vec(&config).unwrap()).unwrap();
        let view = Arc::new(Memory::default());
        let publisher = projection::Publisher::new(
            d.objects.clone(),
            view.clone(),
            config["control_projection"]["store"]["object"]
                .as_str()
                .unwrap(),
            config["s_ctl_ms"].as_u64().unwrap(),
        )
        .unwrap();
        publisher.publish(tenant, None, unix_ms).unwrap();
        let trust = GatewayTrust::start_projection_on(
            GatewayTrustConfig::read(&file).unwrap(),
            view,
            Some(projection::ClockProof::for_test(50)),
        )
        .unwrap();
        let mounts = [seed_tests::private_dir(), seed_tests::private_dir()];
        let mut folders = mounts.iter();
        let routers = services.map(|service| {
            let projection = delivery::installer_process::reader_projection(
                &self.sent,
                folders.next().unwrap().path(),
            );
            crate::server::router(
                service
                    .with_secret_projection(Some(projection))
                    .with_gateway_trust(&trust),
            )
        });
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let ingress = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let router = routers[observed.fetch_add(1, Ordering::SeqCst) % 2].clone();
            async move { router.oneshot(request).await.unwrap() }
        });
        let host = resolved
            .endpoint
            .strip_prefix("https://")
            .unwrap()
            .to_owned();
        let site = Site::start(&host, ingress);
        let desired = resolved.profile.bodies()[binding.app()].clone();
        let mut applied = self.sent.clone();
        applied["properties"]["template"]["scale"] =
            desired["properties"]["template"]["scale"].clone();
        for secret in applied["properties"]["configuration"]["secrets"]
            .as_array_mut()
            .unwrap()
        {
            secret.as_object_mut().unwrap().remove("value");
        }
        let platform = FleetReads(move |request: &Request| {
            arm::record_reader_fleet(request, &desired, &applied, &names)
        });
        let ops = d.ops.clone();
        let objects = d.objects.clone();
        let signer = self.signer.clone();
        let origin = resolved.clone();
        let serving = ServingReads(move |request: &Request, fleet: &PlatformFleet| {
            let reads = delivery::installer_process::azurite(&request.binding)?;
            let state = arm::record_reader_origins(&origin, 3, false, None, |arm| {
                request.probe_active(
                    fleet,
                    &reads,
                    &ops,
                    &objects,
                    &signer,
                    &Transport::loopback(arm, &site, &host),
                )
            })?;
            Ok(recorded(request, state))
        });
        let evidence = worker::ReaderEvidence::collect(
            &binding,
            &permissions(resolved),
            Box::new(platform),
            Box::new(serving),
            Some(Rc::new(port.clone())),
        )
        .unwrap();
        let op = &reader.operation_id;
        assert!(
            arm::record_reader_attempt(
                op,
                resolved,
                arm::ReaderAttempt::Resume { eligible: true },
                |adapter| {
                    let result = worker::work_readers(
                        &d.objects,
                        &d.ops,
                        &worker::installer_test_proofs(),
                        &evidence,
                        adapter,
                        op,
                        ATTEMPT,
                        now(),
                    )
                    .unwrap();
                    assert_eq!(result.error.map(|e| e.code), None);
                    assert_eq!(result.outcome, worker::Outcome::Applied);
                }
            )
            .is_none()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        route.reader = Some(resolved.endpoint.clone());
        assert_eq!(d.objects.read().unwrap().0.record_for(tenant), Some(&route));
        assert!(matches!(
            d.ops.terminal(op).unwrap().unwrap().outcome,
            TerminalOutcome::Succeeded { .. }
        ));
        drop(evidence);
        trust.stop();
    }
}

// Preserve the original Blob versions until the first local CAS.
struct Fork {
    local: Memory,
    frozen: BTreeMap<String, Blob>,
}

impl Fork {
    fn snapshot(store: &dyn ObjectStore, prefix: &str) -> Self {
        let mut frozen = BTreeMap::new();
        for name in store.list(prefix).unwrap() {
            let blob = store.get(&name, 16 << 20).unwrap();
            frozen.insert(name, blob);
        }
        Self {
            local: Memory::default(),
            frozen,
        }
    }
}

impl ObjectStore for Fork {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        match self.local.get(name, max) {
            Err(StoreError::NotFound) if self.frozen.contains_key(name) => {
                let blob = &self.frozen[name];
                if blob.bytes.len() as u64 > max {
                    return Err(StoreError::TooLarge);
                }
                Ok(Blob {
                    bytes: blob.bytes.clone(),
                    etag: blob.etag.clone(),
                })
            }
            result => result,
        }
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        if let Some(blob) = self.frozen.get(name) {
            match cond {
                Cond::Create => return Err(StoreError::Conflict),
                Cond::Match(etag) if etag == blob.etag => {
                    return self.local.put(name, bytes, Cond::Create);
                }
                Cond::Match(_) => {}
            }
        }
        self.local.put(name, bytes, cond)
    }

    fn download(&self, _: &str, _: &mut dyn std::io::Write, _: u64) -> Result<u64, StoreError> {
        panic!("unexpected payload download")
    }

    fn put_file(&self, _: &str, _: &Path, _: Cond<'_>) -> Result<String, StoreError> {
        panic!("unexpected upload")
    }

    fn delete(&self, _: &str) -> Result<(), StoreError> {
        panic!("unexpected deletion")
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        let mut names = self.local.list(prefix)?;
        names.extend(
            self.frozen
                .keys()
                .filter(|s| s.starts_with(prefix))
                .cloned(),
        );
        names.sort();
        names.dedup();
        Ok(names)
    }
}

pub(super) fn first_reader(
    source: &Deployments,
    create: &Intent,
    reader: &Intent,
    (proof, route): (Proof, Route),
    resolved: &reader_inputs::Resolved,
    enrollment: reader_inputs::CredentialEnrollment<'_>,
    exact_plan: &Value,
) -> Dispatched {
    let op = &create.operation_id;
    let tenant = &create.tenant_id;
    let (object, prefix) = Deployments::names("bootstrap/", "state.json");
    assert_eq!(source.ops.prefix, prefix);
    let mut fork = Fork::snapshot(&*source.ops.store, "bootstrap/");
    let (store, archive) = enrollment.port.coordination();
    let guard = format!("{archive}{}", guard::OBJECT);
    let original = store.get(&guard, 4096).unwrap();
    let guard_version = original.etag.clone();
    fork.frozen.insert(guard.clone(), original);
    let fork = Arc::new(fork);
    let guards = Guards::new(fork.clone(), &archive);
    let dir = seed_tests::private_dir();
    let key = format!("tenant-seed-{op}.key");
    let admin = &source.locked_admin.as_ref().unwrap().0;
    fs::copy(admin.join(&key), dir.path().join(&key)).unwrap();
    let mut d = lock_admin(Deployments::new(fork.clone(), &object, &prefix), dir.path());
    let token = dir.path().join(format!("tenant-reader-token-{tenant}.key"));
    let held = Arc::new(d.locked_admin.take().unwrap());
    let named = Some(reader.operation_id.as_str());
    assert!(d.work_reader_source(None, Some(&held)).is_none());
    assert!(d.work_reader_source(named, None).is_none());
    let acquire = d.work_reader_source(named, Some(&held)).unwrap();
    assert!(d.custody().is_err());
    let app = &resolved.reader.resource;
    let request = || ReaderRequest {
        operation: &reader.operation_id,
        tenant,
        app,
        body: &resolved.profile.bodies()[app],
        files: &resolved.secrets,
        key_ref: resolved.key_secret_ref.as_deref(),
        enrollment: Some(enrollment),
    };
    let credentials = || acquire(request());
    assert!(credentials().is_err());
    assert!(!token.exists());
    assert!(proof.clocked && proof.authenticated);
    let delivered = d.ops.delivered(op).unwrap();
    let activate = || {
        activate_create(
            &d.ops,
            &d.objects,
            &guards,
            create,
            &route,
            &proof,
            &delivered,
            now(),
            || Ok(now()),
        )
    };
    let anchor = d
        .ops
        .name(op, &format!("successor-activation-{}.json", proof.digest));
    assert!(d.ops.get(&anchor).unwrap().is_none());
    for name in [&guard, &d.ops.name(op, "successor-delivery.json")] {
        fork.local.set_raw(name, &fork.frozen[name].bytes);
        assert!(activate().is_err());
        assert!(d.ops.get(&anchor).unwrap().is_none());
        assert!(reserved_create(&d.objects.read().unwrap().0, create));
        fork.local.delete(name).unwrap();
    }
    fork.local.set_raw(&anchor, b"{}");
    assert!(activate().is_err());
    assert!(reserved_create(&d.objects.read().unwrap().0, create));
    fork.local.delete(&anchor).unwrap();
    let changed = fork.clone();
    let intent_name = d.ops.name(op, "successor-delivery.json");
    fork.local.hook(
        crate::server::cloud_backup::fake::Op::Put,
        &anchor,
        move || {
            changed
                .local
                .set_raw(&intent_name, &changed.frozen[&intent_name].bytes);
        },
    );
    assert!(activate().is_err());
    assert!(d.ops.get(&anchor).unwrap().is_some());
    fork.local
        .remove(&d.ops.name(op, "successor-delivery.json"));
    assert!(reserved_create(&d.objects.read().unwrap().0, create));
    assert!(credentials().is_err());
    assert!(!token.exists());
    let sealed = activate().unwrap();
    assert!(
        matches!(sealed.outcome(), TerminalOutcome::Succeeded { receipt } if receipt.proof_digest == proof.digest)
    );
    assert_eq!(d.objects.read().unwrap().0.record_for(tenant), Some(&route));
    guards.check_transfer().unwrap();
    let released = guards.current().unwrap().unwrap();
    assert_eq!(released.state, guard::State::Released);
    assert_eq!(released.operation_id, *op);
    assert_eq!(released.tenant, *tenant);
    let saved = fork.local.raw(&anchor).unwrap();
    assert_eq!(sha256_hex(&saved), proof.digest);
    fork.local.delete(&anchor).unwrap();
    assert_eq!(activate().unwrap().outcome(), sealed.outcome());
    assert!(fork.local.raw(&anchor).is_none());
    assert!(credentials().is_err());
    fork.local.set_raw(&anchor, b"{}");
    assert!(credentials().is_err());
    fork.local.set_raw(&anchor, &saved);
    for file in [
        "successor-approval.json",
        "successor-deployment-approval.json",
        "successor-delivery.json",
        "binding.json",
        "reader-trust.json",
        "seed-key-custody.json",
    ] {
        let name = d.ops.name(op, file);
        if file.starts_with("successor-") {
            fork.local.set_raw(&name, &fork.frozen[&name].bytes);
            assert!(credentials().is_err(), "replaced {file}");
        }
        fork.local.set_raw(&name, b"{}");
        assert!(credentials().is_err(), "corrupt {file}");
        assert!(!token.exists());
        fork.local.delete(&name).unwrap();
    }
    let journal = d.ops.name(op, "journal.json");
    let closed = fork.local.raw(&journal).unwrap();
    fork.local.set_raw(&journal, &fork.frozen[&journal].bytes);
    assert!(credentials().is_err());
    fork.local.set_raw(&journal, &closed);
    assert!(!token.exists());
    let planned = aca::reader_apps(&d.ops, &d.objects, reader, Some(&resolved.endpoint))
        .unwrap_or_else(|e| panic!("reader anchor: {}", e.code));
    assert!(planned.readers.is_empty());
    assert_eq!(planned.writers.len(), 1);
    let installed = planned.installed.unwrap();
    assert_eq!(installed.create, *op);
    assert!(installed.check_enrollment(None).is_err());
    let lock = dir.path().join(CONTROL_STATE_LOCK);
    let original_lock = dir.path().join("held.lock");
    fs::rename(&lock, &original_lock).unwrap();
    fs::File::create_new(&lock).unwrap();
    for invalid in [
        ReaderRequest {
            operation: op,
            ..request()
        },
        ReaderRequest {
            key_ref: None,
            ..request()
        },
        ReaderRequest {
            enrollment: None,
            ..request()
        },
    ] {
        assert_eq!(
            acquire(invalid).err().unwrap().code,
            "reader_secret_source_unproven"
        );
    }
    assert_eq!(
        credentials().err().unwrap().code,
        "seed_key_custody_unproven"
    );
    assert!(!token.exists());
    fs::rename(&original_lock, &lock).unwrap();
    // Approve the exact-fit plan on a separate copy of the activated
    // controller. Delay it until the same writer has replaced its baseline.
    let copy = Fork::snapshot(&*fork, "bootstrap/");
    let delayed = Deployments::new(Arc::new(copy), &object, &prefix);
    accept(
        &delayed,
        &create.principal,
        Kind::SetReaders,
        Some(tenant),
        serde_json::from_value(exact_plan["submission"].clone()).unwrap(),
        now(),
    )
    .unwrap();
    let draft = serde_json::from_value(exact_plan["approval_draft"].clone()).unwrap();
    assert!(
        archive_target::approve_readers(&delayed.ops, &draft)
            .unwrap()
            .1
    );
    let id = exact_plan["reader_operation_id"].as_str().unwrap();
    let intent = delayed.ops.load(id).unwrap().intent;
    let exact = DelayedReader(delayed, intent);
    let (fit, _) = check_exact(&exact, enrollment.port, "adapter_reached");
    let early = Arc::new(Fork::snapshot(&*exact.0.ops.store, "bootstrap/"));
    let early_dir = seed_tests::private_dir();
    fs::copy(admin.join(&key), early_dir.path().join(&key)).unwrap();
    let early_controller = Deployments::new(early.clone(), &object, &prefix);
    model_overlay(early_dir.path());
    let early_source = early_controller
        .work_reader_source(
            Some(id),
            Some(&Arc::new(hold_admin_dir(early_dir.path(), "").unwrap())),
        )
        .unwrap();
    assert!(matches!(hold_admin_dir(early_dir.path(), ""), Err(e) if e.code == "admin_dir_busy"));
    assert!(
        dispatch(
            &early_controller,
            &exact.1,
            &fit,
            enrollment.port,
            arm::ReaderAttempt::Create(early_source),
        )
        .is_some()
    );
    assert!(hold_admin_dir(early_dir.path(), "").is_ok());
    model_overlay(dir.path());
    let started = Deployments::new(early, &object, &prefix);
    assert!(
        d.ops
            .journal(&reader.operation_id)
            .unwrap()
            .attempt
            .is_none()
    );
    let sent = dispatch(
        &d,
        reader,
        resolved,
        enrollment.port,
        arm::ReaderAttempt::Create(acquire.clone()),
    )
    .unwrap();
    assert!(token.exists());
    let first = credentials().unwrap();
    assert!(
        first.database.unwrap().writer_binding()["projected_sha256"] == installed.projected_sha256
    );
    assert!(first.token.expose() == credentials().unwrap().token.expose());
    drop(acquire);
    d.locked_admin = Some(Arc::try_unwrap(held).unwrap());
    assert!(
        dispatch(
            &d,
            reader,
            resolved,
            enrollment.port,
            arm::ReaderAttempt::Resume { eligible: false }
        )
        .is_none()
    );
    let secrets = sent["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap();
    assert_eq!(secrets.len(), resolved.secrets.len() + 2);
    for (actual, expected) in secrets.iter().zip(&resolved.secrets) {
        assert_eq!(actual["name"], expected.name);
        assert!(actual["value"].as_str().unwrap().as_bytes() == expected.bytes);
    }
    let [token, key] = &secrets[resolved.secrets.len()..] else {
        unreachable!()
    };
    assert_eq!(token["name"], resolved.token_secret_ref);
    assert!(token["value"] == first.token.expose());
    assert_eq!(key["name"].as_str(), resolved.key_secret_ref.as_deref());
    assert!(sha256_hex(key["value"].as_str().unwrap().as_bytes()) == installed.projected_sha256);
    assert!(token["value"] != key["value"]);
    assert_eq!(d.objects.read().unwrap().0.record_for(tenant), Some(&route));
    assert!(source.ops.get(&anchor).unwrap().is_none());
    assert!(
        !admin
            .join(format!("tenant-reader-token-{tenant}.key"))
            .exists()
    );
    assert_eq!(store.get(&guard, 4096).unwrap().etag, guard_version);
    assert!(source.ops.terminal(op).unwrap().is_none());
    assert!(reserved_create(&source.objects.read().unwrap().0, create));
    model_overlay(admin);
    Dispatched {
        sent,
        controller: Arc::new(d),
        _dir: dir,
        fork,
        reader: reader.clone(),
        resolved: resolved.clone(),
        exact,
        started,
        signer: Rc::new(
            source
                .custody()
                .unwrap()
                .recorded_validator(&source.ops, tenant)
                .unwrap()
                .signer,
        ),
    }
}

const ATTEMPT: &str = "installed-reader";

fn check_exact(
    DelayedReader(d, reader): &DelayedReader,
    port: &Sets,
    expected: &str,
) -> (
    reader_inputs::Resolved,
    crate::server::reader_apply::enrollment::VerifiedEnrollment,
) {
    let ops = &d.ops;
    let op = &reader.operation_id;
    let binding =
        evidence::Binding::for_reader(ops, &d.objects, reader, ATTEMPT, Some(port)).unwrap();
    let stored = archive_target::for_reader(ops, reader).unwrap();
    let (snapshot, before) = d.objects.read().unwrap();
    let (resolved, verified) = reader_inputs::dispatch_change(
        ops,
        reader_inputs::ReaderClass::Managed,
        &ops.load(op).unwrap(),
        &stored,
        Some(port),
        snapshot
            .record_for(&reader.tenant_id)
            .map(|route| route.binding_generation),
    )
    .unwrap();
    let scope = evidence::collect_scope(&binding, &permissions(&resolved)).unwrap();
    let evidence = worker::ReaderEvidence {
        coordination: Some(Rc::new(port.clone())),
        scope: Some(Rc::new(scope)),
        observe: Some(Box::new(|_| panic!("no deployment"))),
    };
    let result = worker::work_readers(
        &d.objects,
        ops,
        &worker::installer_test_proofs(),
        &evidence,
        &|_, _| {
            Err(conflict(
                "adapter_reached",
                "stop before identity or credential staging",
            ))
        },
        op,
        ATTEMPT,
        now(),
    )
    .unwrap();
    assert_eq!(result.error.map(|e| e.code), Some(expected));
    assert!(ops.journal(op).unwrap().attempt.is_none());
    assert_eq!(d.objects.read().unwrap().1, before);
    (resolved, verified.unwrap())
}

fn permissions(
    resolved: &reader_inputs::Resolved,
) -> impl evidence::EffectivePermissionSource + '_ {
    Permissions(|request: &evidence::Request| {
        let mut permissions = access();
        permissions.subject.identity = resolved.identity.clone();
        permissions.subject.directory_tenant = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into();
        permissions.subject.principal = "5f5f5f5f-6a6a-7b7b-8c8c-9d9d9d9d9d9d".into();
        for permission in &mut permissions.permissions {
            permission.path = if permission.access == Access::ReadObject {
                "tenants/bootstrap/control/projection.json".into()
            } else {
                permission
                    .path
                    .replace("tenants/contoso/", "tenants/bootstrap/")
            };
        }
        Ok(recorded(request, permissions))
    })
}

fn dispatch(
    d: &Deployments,
    reader: &Intent,
    resolved: &reader_inputs::Resolved,
    port: &Sets,
    mode: arm::ReaderAttempt,
) -> Option<Value> {
    let attempt = ATTEMPT;
    let op = &reader.operation_id;
    let binding =
        evidence::Binding::for_reader(&d.ops, &d.objects, reader, attempt, Some(port)).unwrap();
    let scope = evidence::collect_scope(&binding, &permissions(resolved)).unwrap();
    let evidence = worker::ReaderEvidence {
        coordination: Some(Rc::new(port.clone())),
        scope: Some(Rc::new(scope)),
        observe: Some(Box::new(|_| {
            Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "reader_not_started",
                "no installed reader yet",
            ))
        })),
    };
    arm::record_reader_attempt(op, resolved, mode, |adapter| {
        let result = worker::work_readers(
            &d.objects,
            &d.ops,
            &worker::installer_test_proofs(),
            &evidence,
            adapter,
            op,
            attempt,
            now(),
        )
        .unwrap();
        assert_eq!(result.error.map(|e| e.code), Some("reader_not_started"));
        assert_eq!(result.outcome, worker::Outcome::Failed);
        assert!(d.ops.terminal(op).unwrap().is_none());
    })
}
