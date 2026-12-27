//! Read-only observation of an already claimed successor. No projection
//! publication, installer receipt, route change or activation proof.
use super::*;
use aca::evidence::{https, providers::RunningReplica};

type ReadOrigin<'a> =
    dyn Fn(&str, &str, &Value) -> Option<(Value, aca::Observed, RunningReplica)> + 'a;

pub(in crate::server::tenant_provisioning) struct Probe<'a> {
    pub(in crate::server::tenant_provisioning) http: reqwest::blocking::Client,
    pub(in crate::server::tenant_provisioning) origin: Box<ReadOrigin<'a>>,
    pub(in crate::server::tenant_provisioning) clock: arm::Clock,
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::server::tenant_provisioning) capture:
        Option<&'a std::cell::OnceCell<(Proof, Route)>>,
}

pub(super) struct Expected<'a> {
    pub activation: activation::Witness,
    pub authority: &'a AuthorityStore,
    pub enrollment: reader_inputs::CredentialEnrollment<'a>,
    pub manifest: &'a str,
    pub app: &'a str,
    pub replica: &'a str,
    pub body: &'a Value,
    pub epoch: u64,
    pub claim: &'a str,
    pub projection: &'a Value,
    pub seed: &'a SeedReceipt,
}

impl Probe<'_> {
    pub(in crate::server::tenant_provisioning) fn managed(
        operation: &str,
        controller: &str,
    ) -> Result<Self, ApiError> {
        let arm = arm::ArmClient::new(
            BTreeMap::new(),
            cloud_backup::azure::IdentitySource::from_env(),
            Some(controller.to_owned()),
        )?
        .with_bound_creates(operation)?;
        Ok(Self {
            http: https::builder().build().map_err(|_| proof_refused())?,
            clock: arm::Clock::default(),
            #[cfg(all(test, target_os = "linux"))]
            capture: None,
            origin: Box::new(move |id, owner, body| {
                let app = arm.installed_writer(id, owner, body)?;
                let inventory = arm.successor_inventory(id, body, &app)?;
                let replica = arm.successor_replica(id, body, &inventory)?;
                Some((app, inventory, replica))
            }),
        })
    }

    pub(super) fn observe(
        &self,
        request: &Request<'_>,
        d: &Deployments,
        publisher: &projection::Publisher,
        signer: &ValidatorSigner,
        expected: &Expected<'_>,
        recheck: impl Fn() -> Result<(), ApiError>,
    ) -> Result<Value, ApiError> {
        let ops = d.ops();
        let intent = request.intent;
        let tenant = &intent.tenant_id;
        let pending = request.pending(expected.seed);
        let source = publisher.source();
        // Charge the complete readback to the original Pending window even if
        // the wall clock stalls. This is not a cross-host serving clock.
        let now = || self.clock.now().ok_or_else(proof_refused);
        now()?;
        let (state, version) = source.read()?;
        let grant = request.check_slot(ops, &state, expected.seed)?;
        if version.trim().is_empty() {
            return Err(proof_refused());
        }
        let inspect = || publisher.observe_pending(tenant, &pending, &state, unix_ms);
        let (witness, etag) = inspect()?;
        let remaining = || witness.remaining_window(now()?);
        let owner = format!("{}:{tenant}", aca::OWNER_TAG);
        let origin =
            || (self.origin)(expected.app, &owner, expected.body).ok_or_else(proof_refused);
        let observed = origin()?;
        let (app, writer, replica) = &observed;
        if replica.name != expected.replica {
            return Err(proof_refused());
        }
        let host = Served::fqdn_of(expected.app, app).ok_or_else(proof_refused)?;
        let revision = aca::at(app, &["properties", "latestReadyRevisionName"])
            .ok()
            .flatten()
            .and_then(Value::as_str)
            .ok_or_else(proof_refused)?;
        let name = host.split('.').next().ok_or_else(proof_refused)?;
        if revision.len() > arm::NAME_MAX
            || !revision
                .strip_prefix(&format!("{name}--"))
                .is_some_and(|suffix| {
                    !suffix.is_empty()
                        && suffix
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            || aca::at(app, &["properties", "latestRevisionName"])
                .ok()
                .flatten()
                .and_then(Value::as_str)
                != Some(revision)
        {
            return Err(proof_refused());
        }
        let url =
            reqwest::Url::parse(&format!("https://{host}/ready")).map_err(|_| proof_refused())?;
        let ready = Served::ready_get_within(&self.http, &url, remaining()?);
        remaining()?;
        let ready = ready.map_err(|_| proof_refused())?;
        let served = Served::observe(expected.app, app, &ready).ok_or_else(proof_refused)?;
        if served.epoch != expected.epoch
            || served.pending_operation.as_ref() != Some(&intent.operation_id)
            || served.generation != witness.source_generation()
            || served.minimum != served.generation
            || ready["witness_revision"].as_u64() != Some(witness.witness_revision())
            || ready["claim_receipt_sha256"].as_str() != Some(expected.claim)
            || ready.get("secret_projection") != Some(expected.projection)
        {
            return Err(proof_refused());
        }
        // Never send a validator envelope based only on the earlier ARM
        // read. The same app and Pending version must bracket the signed GET.
        let confirm = || {
            if origin()? != observed {
                return Err(proof_refused());
            }
            recheck()?;
            let (live, current) = source.read()?;
            let active = request.check_slot(ops, &live, expected.seed)?;
            if current != version
                || credentials::Principal::of(&active) != credentials::Principal::of(&grant)
                || inspect()?.1 != etag
            {
                return Err(proof_refused());
            }
            request.confirm_pending(d)?;
            witness.check_window(now()?)
        };
        confirm()?;
        let signed = served.authenticate(
            signer,
            &grant,
            &pending.audience,
            served.generation,
            unix_ms(),
            |url, token| {
                let timeout = remaining().map_err(|e| e.code)?;
                let (status, listing) =
                    https::writer_listing_within(&self.http, url, token, timeout)?;
                if listing["claim_receipt_sha256"].as_str() != Some(expected.claim)
                    || listing.get("seed_install").is_some()
                {
                    return Err("writer_claim_mismatch".into());
                }
                Ok(status)
            },
        );
        remaining()?;
        signed?;
        let readiness = Readiness {
            archive_manifest_sha256: expected.manifest.to_owned(),
            writer: writer.clone(),
            policy_generation_required: witness.source_generation(),
            policy_generation_observed: served.minimum,
            projection_generation: witness.source_generation(),
            route: served.writer_route(intent, &pending.audience, pending.lineage, expected.epoch),
            served,
            authenticated: true,
        };
        let observe = |clock: Option<&projection::ClockProof>| {
            let proof = prove(ops, expected.authority, intent, &readiness, clock)?;
            expected
                .activation
                .bind(proof, publisher, &pending, &etag, expected.enrollment)
        };
        let proof = observe(None)?;
        #[cfg(all(test, target_os = "linux"))]
        let clocked = self
            .capture
            .map(|_| observe(Some(&projection::ClockProof::for_test(50))))
            .transpose()?;
        confirm()?;
        #[cfg(all(test, target_os = "linux"))]
        if let (Some(capture), Some(clocked)) = (self.capture, clocked) {
            assert!(capture.set((clocked, readiness.route.clone())).is_ok());
        }
        let mut report = ready::report(&proof, &readiness.route);
        report["stage"] = json!("writer_observed");
        report["admission"] = json!("pending");
        report["deployable"] = json!(false);
        report["activated"] = json!(false);
        report["app_resource_id"] = json!(expected.app);
        report["revision"] = json!(revision);
        report["epoch"] = json!(expected.epoch);
        report["claim_receipt_sha256"] = json!(expected.claim);
        report["generation"] = json!(readiness.served.generation);
        report["witness_revision"] = json!(witness.witness_revision());
        report["secret_projection"] = expected.projection.clone();
        Ok(report)
    }
}
