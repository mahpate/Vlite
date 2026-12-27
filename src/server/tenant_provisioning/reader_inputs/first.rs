//! Prepare, but never submit or approve, the first encrypted reader fleet.
use super::*;
use crate::server::authority::Record;
use seed::custody::runtime;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct FirstReader {
    pub(in crate::server::tenant_provisioning) request_id: String,
    pub(in crate::server::tenant_provisioning) identity: Identity,
    pub(in crate::server::tenant_provisioning) environment_default_domain: String,
    pub(in crate::server::tenant_provisioning) min_replicas: u32,
    pub(in crate::server::tenant_provisioning) max_replicas: u32,
    pub(in crate::server::tenant_provisioning) capacity_bytes: u64,
}

fn invalid() -> ApiError {
    profile_invalid(
        "the encrypted reader needs the original linked writer and a distinct reader identity",
    )
}

impl FirstReader {
    pub(in crate::server::tenant_provisioning) fn spec(
        &self,
        ops: &Operations,
        loaded: &Loaded,
        profile: &aca::Profile,
        target: &TargetBinding,
        public_keys: Value,
    ) -> Result<Spec, ApiError> {
        let create = &loaded.intent;
        if self.identity.nil_client() || !self.identity.valid() {
            return Err(invalid());
        }
        if !text(&self.request_id) || self.request_id.len() > 256 {
            return Err(profile_invalid(
                "the reader request needs an idempotency key",
            ));
        }
        let op = Operations::operation_id(&create.principal, &self.request_id);
        let name = aca::bound_app_name(&op, "reader").ok_or_else(invalid)?;
        let (parent, _) = target
            .app_resource_id
            .rsplit_once('/')
            .ok_or_else(invalid)?;
        let body = profile
            .installer_body(&create.operation_id)
            .ok_or_else(invalid)?;
        let location = body["location"].as_str().ok_or_else(invalid)?;
        let container = &body["properties"]["template"]["containers"][0];
        let domain = &self.environment_default_domain;
        let host = aca_host(&name, location, domain).ok_or_else(|| {
            endpoint_invalid("the reader must use its writer's ACA region and internal domain")
        })?;
        Ok(Spec {
            encrypted_operation: Some(op),
            tenant_id: create.tenant_id.clone(),
            reader_app_id: format!("{parent}/{name}"),
            environment_id: target.environment_resource_id.clone(),
            location: location.into(),
            endpoint: format!("https://{host}"),
            audience: runtime::audience(&create.tenant_id),
            image: container["image"].as_str().ok_or_else(invalid)?.into(),
            generation: 1,
            token_secret_ref: format!("{}-g1", aca::READER_TOKEN_PREFIX),
            projection_deployment_id: Some(target.target_id.clone()),
            min_replicas: self.min_replicas,
            max_replicas: self.max_replicas,
            cpu: container["resources"]["cpu"].as_f64().ok_or_else(invalid)?,
            memory: container["resources"]["memory"]
                .as_str()
                .ok_or_else(invalid)?
                .into(),
            capacity_bytes: self.capacity_bytes,
            staleness_bound_ms: runtime::S_CTL_MS,
            reader_poll_interval_ms: runtime::POLL_MS,
            s_ctl_ms: runtime::S_CTL_MS,
            poll_interval_ms: runtime::POLL_MS,
            skew_ms: runtime::SKEW_MS,
            max_lifetime_ms: runtime::MAX_LIFETIME_MS,
            readiness_propagation_ms: runtime::PROPAGATION_MS,
            control_object: runtime::CONTROL_OBJECT.into(),
            archive: archive_target::writer(ops, loaded, profile)?,
            identity: self.identity.clone(),
            public_keys,
        })
    }

    pub(in crate::server::tenant_provisioning) fn plan(
        &self,
        ops: &Operations,
        create: &Intent,
        target: &TargetBinding,
        public_keys: Value,
        sets: &cloud_backup::Sets,
        landed: &Record,
    ) -> Result<(Value, VerifiedEnrollment), ApiError> {
        let (loaded, profile, _) = archive_target::linked_writer(ops, &target.target_id)?;
        let Payload::Create {
            archive_target: Some(original),
            ..
        } = &create.payload
        else {
            return Err(invalid());
        };
        if loaded.intent != *create {
            return Err(invalid());
        }
        let spec = self.spec(ops, &loaded, &profile, target, public_keys)?;
        let op = spec.encrypted_operation.as_deref().ok_or_else(invalid)?;
        let body = profile
            .installer_body(&create.operation_id)
            .ok_or_else(invalid)?;
        let pair = generate(&spec)?;
        let bytes = retained_archive_target(&pair.profile)?;
        let verified = enrollment::verify(
            sets,
            &spec.archive.prefix,
            &bytes,
            Expect {
                lifecycle: Some(landed.clone()),
                // An unrouted, empty Create has never had a memory binding.
                route_binding_generation: 0,
            },
        )?;
        let mut pair = with_enrollment(pair, &spec.archive.prefix, &verified)?;
        let mut doc: Value = serde_json::from_slice(&pair.profile).map_err(|_| invalid())?;
        doc["schema"] = json!(INTERNAL_SCHEMA);
        doc["resources"][0]["body"]["properties"] =
            json!({"defaultDomain":self.environment_default_domain});
        if let Some(entries) = body.pointer("/properties/configuration/registries") {
            let server = entries[0]["server"].as_str().ok_or_else(invalid)?;
            doc["resources"][1]["body"]["properties"]["configuration"]["registries"] =
                json!([{"server":server,"identity":self.identity.resource_id}]);
        }
        pair.profile = serde_json::to_vec(&doc).map_err(|_| invalid())?;
        let resolved = interpret(
            &pair.profile,
            &pair.scaling,
            &spec.archive,
            Some(&verified),
            op,
            std::slice::from_ref(&target.app_resource_id),
            (self.min_replicas, self.max_replicas),
        )?;
        let approval = Approval {
            delivery: resolved.delivery_digests(),
            reader_profile: resolved.reader_profile,
            scaling_rule: resolved.scaling_rule,
            tenant_id: resolved.tenant_id,
            reader_app_id: resolved.reader.resource,
            environment_id: resolved.environment_id,
            endpoint: resolved.endpoint,
            audience: resolved.audience,
            token_secret_ref: resolved.token_secret_ref,
            key_secret_ref: resolved.key_secret_ref,
            identity: resolved.identity,
        };
        let request = Payload::SetReaders {
            tenant_id: create.tenant_id.clone(),
            fleet: Fleet::Present {
                min_replicas: self.min_replicas,
                max_replicas: self.max_replicas,
                reader_profile: approval.reader_profile.clone(),
                scaling_rule: approval.scaling_rule.clone(),
                read_routing: ReadRouting::WriterOnly,
            },
        };
        request.validate()?;
        if let Some(prior) = ops.read_intent(op)? {
            if prior.principal != create.principal
                || prior.tenant_id != create.tenant_id
                || prior.idempotency_key_digest != sha256_hex(self.request_id.as_bytes())
                || prior.payload != request
                || prior.request_digest
                    != sha256_hex(&serde_json::to_vec(&request).map_err(internal)?)
            {
                return Err(conflict(
                    "operation_request_conflict",
                    "the reader request ID is already in use",
                ));
            }
            let retained = ops.load(op)?;
            if retained.intent != prior
                || prior.contents.iter().ne(retained.contents.keys())
                || retained.contents.len() != 2
                || retained.contents.get(&approval.reader_profile) != Some(&pair.profile)
                || retained.contents.get(&approval.scaling_rule) != Some(&pair.scaling)
                || archive_target::for_reader(ops, &prior)?
                    .approval
                    .is_some_and(|stored| stored != approval)
            {
                return Err(state_invalid());
            }
        }
        let text = |bytes| String::from_utf8(bytes).map_err(|_| invalid());
        let plan = json!({
            "stage":"reader_plan", "reader_operation_id":op,
            "submission":{"idempotency_key":self.request_id, "request":request,
                "contents":[text(pair.profile)?,text(pair.scaling)?]},
            "approval_draft":{"deployment_id":target.target_id,"generation":original.generation,"approval":approval}
        });
        Ok((plan, verified))
    }
}
