//! A profile is one preallocated pair, not authority to deploy either app.
//! Keep both operation identities stable across retries and catalog changes.
use super::*;
use archive_target::DedicatedReader;
use reader_inputs::FirstReader;

const MAX_VECTORS: u64 = (1 << 53) - 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    principal: String,
    writer: Submission,
    reader: FirstReader,
}

pub(super) struct Slot {
    profile: Profile,
    binding: DedicatedReader,
    writer_resource: String,
    writer_client: String,
    label: String,
    ceiling: Option<u64>,
}

pub(in crate::server::tenant_provisioning) enum CreateRequest {
    Dedicated(Create),
    Explicit(Box<Submission>),
}

impl<'de> Deserialize<'de> for CreateRequest {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // An untagged enum discards the field-level errors from both formats.
        let value = crate::server::unique_json::UniqueJson::deserialize(d)?.0;
        if value.get("dedicated_profile").is_some() {
            Create::deserialize(value).map(Self::Dedicated)
        } else {
            Box::deserialize(value).map(Self::Explicit)
        }
        .map_err(serde::de::Error::custom)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct Create {
    dedicated_profile: String,
    name: String,
    #[serde(default, deserialize_with = "limit")]
    max_vectors: Option<u64>,
}

fn limit<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    u64::deserialize(d).map(Some)
}

pub(super) fn binding(payload: &Payload) -> Option<&DedicatedReader> {
    match payload {
        Payload::Create {
            archive_target: Some(target),
            ..
        } => target.dedicated_reader.as_deref(),
        _ => None,
    }
}

// The retained target is a superset of the public submission format.
pub(super) fn unbound_request<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Payload, D::Error> {
    let payload = Payload::deserialize(d)?;
    if binding(&payload).is_some() {
        return Err(serde::de::Error::custom(
            "use a configured dedicated profile",
        ));
    }
    Ok(payload)
}

fn uuid(key: &str) -> bool {
    reader_inputs::guid(key)
        && !key.bytes().any(|c| c.is_ascii_uppercase())
        && key.as_bytes()[14] == b'4'
        && matches!(key.as_bytes()[19], b'8' | b'9' | b'a' | b'b')
}

const PLAN: &str = "dedicated-reader-plan.json";
const ORDINARY: &[u8] = br#"{"schema":"vlite.request-owner/1","ordinary":true}"#;

fn reserved() -> ApiError {
    conflict(
        "operation_request_conflict",
        "the request ID belongs to a different operation or dedicated ACA profile",
    )
}

fn owner(op: &str, digest: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema":"vlite.request-owner/1", "operation_id":op, "request_digest":digest
    }))
    .expect("string fields serialize")
}

fn owner_name(ops: &Operations, key_digest: &str) -> String {
    format!("{}/request-owners/{key_digest}.json", ops.prefix)
}

fn retain(ops: &Operations, name: &str, expected: &[u8]) -> Result<(), ApiError> {
    if !ops.create(name, expected)? && ops.get(name)?.ok_or_else(indeterminate)?.0 != expected {
        return Err(reserved());
    }
    Ok(())
}

/// A catalog can be replaced while a writer is still Pending. Dedicated
/// UUIDs are exclusive across principals; ordinary requests share a marker
/// and keep their normal (principal, key) idempotency. Neither half of a
/// partial pair is an intent. Only the identical Create can finish it.
pub(super) fn reserve_keys(
    ops: &Operations,
    actor: &str,
    key: &str,
    payload: &Payload,
    op: &str,
    digest: &str,
    paired_create: Option<&Intent>,
) -> Result<(), ApiError> {
    if let Some(create) = paired_create {
        let reader = binding(&create.payload).ok_or_else(state_invalid)?;
        if reader.operation_id != op
            || reader.idempotency_key_digest != sha256_hex(key.as_bytes())
            || actor != create.principal
            || payload.kind() != Kind::SetReaders
            || payload.tenant_id() != Some(&create.tenant_id)
        {
            return Err(reserved());
        }
        reader.check_owner(ops, create)?;
        return retain(
            ops,
            &ops.name(op, PLAN),
            &reader.plan_receipt(ops, create, digest)?,
        );
    }
    if !uuid(key) {
        return Ok(());
    }
    let primary = owner_name(ops, &sha256_hex(key.as_bytes()));
    if let Some(reader) = binding(payload) {
        let expected = owner(op, digest);
        let secondary = owner_name(ops, &reader.idempotency_key_digest);
        let mut keys = [primary, secondary];
        keys.sort_unstable();
        for name in &keys {
            if ops.get(name)?.is_some_and(|(bytes, _)| bytes != expected) {
                return Err(reserved());
            }
        }
        for name in keys {
            retain(ops, &name, &expected)?;
        }
        return Ok(());
    }
    retain(ops, &primary, ORDINARY)
}

impl DedicatedReader {
    fn new(profile_id: &str, actor: &str, reader: &FirstReader) -> Self {
        Self {
            profile_id: profile_id.to_owned(),
            operation_id: Operations::operation_id(actor, &reader.request_id),
            idempotency_key_digest: sha256_hex(reader.request_id.as_bytes()),
            identity: reader.identity.clone(),
            environment_default_domain: reader.environment_default_domain.clone(),
            min_replicas: reader.min_replicas,
            max_replicas: reader.max_replicas,
            capacity_bytes: reader.capacity_bytes,
        }
    }

    pub(super) fn matches(&self, principal: &str, reader: &FirstReader) -> bool {
        *self == Self::new(&self.profile_id, principal, reader)
    }

    fn check_owner(&self, ops: &Operations, create: &Intent) -> Result<(), ApiError> {
        if !is_hex(&self.profile_id, 64)
            || !is_hex(&self.operation_id, 32)
            || self.operation_id == create.operation_id
            || self.idempotency_key_digest == create.idempotency_key_digest
            || sha256_hex(&serde_json::to_vec(&create.payload).map_err(internal)?)
                != create.request_digest
        {
            return Err(state_invalid());
        }
        let expected = owner(&create.operation_id, &create.request_digest);
        for digest in [&create.idempotency_key_digest, &self.idempotency_key_digest] {
            if !is_hex(digest, 64)
                || ops
                    .get(&owner_name(ops, digest))?
                    .ok_or_else(state_invalid)?
                    .0
                    != expected
            {
                return Err(state_invalid());
            }
        }
        Ok(())
    }

    fn plan_receipt(
        &self,
        ops: &Operations,
        create: &Intent,
        digest: &str,
    ) -> Result<Vec<u8>, ApiError> {
        // The delivery binds the approved writer projection. The Create
        // binds the deployment and generation; SetReaders binds both files.
        let (delivery, version) = seed::custody::first_writer::confirmed_delivery(ops, create)?;
        serde_json::to_vec(&json!({
            "schema":"vlite.dedicated-reader-plan/1", "operation_id":self.operation_id,
            "create_operation":create.operation_id, "create_request_digest":create.request_digest,
            "tenant_id":create.tenant_id, "request_digest":digest,
            "writer_delivery_sha256":delivery, "writer_delivery_version":version,
        }))
        .map_err(internal)
    }

    pub(super) fn recorded(&self, ops: &Operations, create: &Intent) -> Result<bool, ApiError> {
        self.check_recording(ops, create, None)
    }

    fn check_recording(
        &self,
        ops: &Operations,
        create: &Intent,
        audit_if_missing: Option<&audit::Log>,
    ) -> Result<bool, ApiError> {
        self.check_owner(ops, create)?;
        let Some(intent) = ops.read_intent(&self.operation_id)? else {
            return Ok(false);
        };
        let Payload::SetReaders {
            tenant_id,
            fleet:
                Fleet::Present {
                    min_replicas,
                    max_replicas,
                    reader_profile,
                    scaling_rule,
                    read_routing: control_state::ReadRouting::WriterOnly,
                },
        } = &intent.payload
        else {
            return Err(state_invalid());
        };
        let digest = sha256_hex(&serde_json::to_vec(&intent.payload).map_err(internal)?);
        let retained = ops.load(&self.operation_id)?;
        if intent.principal != create.principal
            || intent.tenant_id != create.tenant_id
            || tenant_id != &create.tenant_id
            || intent.idempotency_key_digest != self.idempotency_key_digest
            || *min_replicas != self.min_replicas
            || *max_replicas != self.max_replicas
            || intent.request_digest != digest
            || ops
                .get(&ops.name(&self.operation_id, PLAN))?
                .ok_or_else(state_invalid)?
                .0
                != self.plan_receipt(ops, create, &digest)?
            || retained.intent != intent
            || intent.contents.iter().ne(retained.contents.keys())
            || retained.contents.len() != 2
            || !retained.contents.contains_key(reader_profile)
            || !retained.contents.contains_key(scaling_rule)
        {
            return Err(state_invalid());
        }
        let linked = archive_target::for_reader(ops, &intent)?;
        if linked.create_operation != create.operation_id
            || linked.create_request_digest != create.request_digest
            || linked
                .approval
                .as_ref()
                .is_some_and(|approval| approval.identity != self.identity)
        {
            return Err(state_invalid());
        }
        // A crash after acceptance can leave only the intent. Only the
        // controller repairs the audit; status and approval are read-only.
        let name = ops.name(&self.operation_id, "dedicated-reader-audit.json");
        let mut event = accepted_event("worker:dedicated-reader", &intent);
        event["create_operation_id"] = json!(create.operation_id);
        let receipt = serde_json::to_vec(&event).map_err(internal)?;
        if let Some((stored, _)) = ops.get(&name)? {
            if stored != receipt {
                return Err(state_invalid());
            }
            return Ok(true);
        }
        let Some(log) = audit_if_missing else {
            return Ok(false);
        };
        log.append(event, true)
            .map_err(|_| internal("cannot audit the dedicated reader request"))?;
        retain(ops, &name, &receipt)?;
        Ok(true)
    }

    pub(super) fn status(&self, ops: &Operations, create: &Intent) -> Result<Value, ApiError> {
        let writer =
            aca::bound_app_name(&create.operation_id, "writer").ok_or_else(state_invalid)?;
        let reader = aca::bound_app_name(&self.operation_id, "reader").ok_or_else(state_invalid)?;
        let recorded = self.recorded(ops, create)?;
        Ok(json!({
            "profile_id":self.profile_id, "writer_app":writer, "reader_app":reader,
            "reader_operation_id":self.operation_id,
            "min_replicas":self.min_replicas, "max_replicas":self.max_replicas,
            "capacity_bytes":self.capacity_bytes, "reader_recorded":recorded,
        }))
    }
}

/// Check the whole slot at startup, before advertising it to a dashboard.
pub(super) fn catalog(profiles: Vec<Profile>) -> Result<BTreeMap<String, Slot>, String> {
    let mut slots = BTreeMap::new();
    let mut claims = BTreeSet::new();
    for profile in profiles {
        let invalid = || runtime_invalid("invalid or conflicting dedicated ACA profile");
        let actor = &profile.principal;
        let writer = &profile.writer;
        let reader = &profile.reader;
        let Payload::Create {
            name,
            max_vectors,
            writer_profile,
            initialization,
            archive_target: Some(target),
            ..
        } = &writer.request
        else {
            return Err(invalid());
        };
        let [identity] = target.writer_identities.as_slice() else {
            return Err(invalid());
        };
        if !(actor == "admin_token"
            || credentials::user_account_id(actor).is_some_and(|id| is_hex(id, 32)))
            || !uuid(&writer.idempotency_key)
            || !uuid(&reader.request_id)
            || name.trim().is_empty()
            || name.len() > 64
            || max_vectors.is_some_and(|n| n > MAX_VECTORS)
            || writer.request.validate().is_err()
            || target.control_projection.is_none()
            || archive_target::check_namespace(target, true).is_err()
            || identity.nil_client()
            || !reader.identity.valid()
            || reader.identity.nil_client()
            || !(1..=16).contains(&reader.max_replicas)
            || !(1..=reader.max_replicas).contains(&reader.min_replicas)
            || !(1..=cloud_backup::MAX_DATABASE_BYTES).contains(&reader.capacity_bytes)
            || writer.contents.len() != 2
        {
            return Err(invalid());
        }
        let deployment = target
            .deployment_id
            .as_deref()
            .filter(|id| {
                crate::server::secret_projection::SecretProjection::valid_deployment_id(id)
            })
            .ok_or_else(invalid)?;
        let op = Operations::operation_id(actor, &writer.idempotency_key);
        let id = sha256_hex(&serde_json::to_vec(&profile).map_err(|_| invalid())?);
        let binding = DedicatedReader::new(&id, actor, reader);
        let writer_name = aca::bound_app_name(&op, "writer").ok_or_else(invalid)?;
        let reader_name =
            aca::bound_app_name(&binding.operation_id, "reader").ok_or_else(invalid)?;
        let content = |digest: &str| {
            writer
                .contents
                .iter()
                .map(String::as_bytes)
                .find(|bytes| sha256_hex(bytes) == digest)
                .ok_or_else(invalid)
        };
        let app = aca::Profile::validate_submission(
            &writer.request,
            &op,
            content(writer_profile)?,
            content(initialization)?,
        )
        .map_err(|_| invalid())?;
        let storage = seed::storage::bindings(&app).map_err(|_| invalid())?;
        let resource = &app
            .resources()
            .iter()
            .find(|r| r.app)
            .ok_or_else(invalid)?
            .resource;
        let group = resource.to_ascii_lowercase();
        let (group, _) = group.split_once("/providers/").ok_or_else(invalid)?;
        let body = app.installer_body(&op).ok_or_else(invalid)?;
        let properties = &body["properties"];
        let ingress = &properties["configuration"]["ingress"];
        let location = body["location"].as_str().ok_or_else(invalid)?;
        if app.resources().len() != 2
            || resource.rsplit('/').next() != Some(&writer_name)
            || body["name"] != writer_name
            || !seed::custody::runtime::matches_identity(body, identity)
            || properties["template"]["scale"] != json!({"minReplicas":1,"maxReplicas":1})
            || ingress["external"] != false
            || ingress["allowInsecure"] != false
            || ingress["targetPort"] != 8080
            || ingress["transport"] != "http"
            || properties["template"]["containers"][0]["args"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(Value::as_str)
                != Some("--archive-before-ack")
            || reader_inputs::aca_host(&reader_name, location, &reader.environment_default_domain)
                .is_none()
        {
            return Err(invalid());
        }
        for workload in [identity, &reader.identity] {
            if !aca::isolation::in_group(group, &workload.resource_id)
                || !claims.insert(workload.resource_id.to_ascii_lowercase())
                || !claims.insert(workload.client_id.clone())
            {
                return Err(invalid());
            }
        }
        for claim in [
            op.clone(),
            binding.operation_id.clone(),
            sha256_hex(writer.idempotency_key.as_bytes()),
            binding.idempotency_key_digest.clone(),
            writer_name,
            reader_name,
            format!("tenants/{deployment}/"),
        ]
        .into_iter()
        .chain(storage)
        {
            if !claims.insert(claim) {
                return Err(invalid());
            }
        }
        slots.insert(
            op,
            Slot {
                binding,
                writer_resource: resource.clone(),
                writer_client: identity.client_id.clone(),
                label: name.clone(),
                ceiling: *max_vectors,
                profile,
            },
        );
    }
    Ok(slots)
}

impl Slot {
    pub(super) fn uses(&self, client: &str) -> bool {
        self.writer_client.eq_ignore_ascii_case(client)
            || self.binding.identity.client_id.eq_ignore_ascii_case(client)
    }
}

impl Deployments {
    pub(in crate::server) fn dedicated_profiles(&self, actor: &str) -> Vec<Value> {
        self.dedicated_aca_profiles.iter()
            .filter(|(_, slot)| slot.profile.principal == actor)
            .map(|(op, slot)| json!({
                "profile_id":slot.binding.profile_id, "label":slot.label, "max_vectors":slot.ceiling,
                "operation_id":op, "writer_app":aca::bound_app_name(op, "writer"),
                "reader_operation_id":slot.binding.operation_id,
                "reader_app":aca::bound_app_name(&slot.binding.operation_id, "reader"),
                "reader":slot.profile.reader
            }))
            .collect()
    }

    pub(super) fn dedicated_submission(
        &self,
        actor: &str,
        request: Create,
    ) -> Result<Submission, ApiError> {
        let slot = self
            .dedicated_aca_profiles
            .values()
            .find(|slot| {
                slot.profile.principal == actor
                    && slot.binding.profile_id == request.dedicated_profile
            })
            .ok_or_else(|| invalid("choose an available dedicated ACA profile"))?;
        if request.name.trim().is_empty()
            || request
                .max_vectors
                .is_some_and(|n| n > slot.ceiling.unwrap_or(MAX_VECTORS))
        {
            return Err(invalid(
                "provide a tenant name and stay within the profile's vector limit",
            ));
        }
        let mut submission = slot.profile.writer.clone();
        let Payload::Create {
            name,
            max_vectors,
            archive_target: Some(target),
            ..
        } = &mut submission.request
        else {
            return Err(state_invalid());
        };
        *name = request.name;
        *max_vectors = request.max_vectors.or(slot.ceiling);
        target.dedicated_reader = Some(Box::new(slot.binding.clone()));
        Ok(submission)
    }
}

pub(super) fn check_submission(
    d: &Deployments,
    actor: &str,
    input: &Submission,
) -> Result<(), ApiError> {
    let key = &input.idempotency_key;
    for (op, slot) in &d.dedicated_aca_profiles {
        let writer = key == &slot.profile.writer.idempotency_key;
        if !writer && key != &slot.profile.reader.request_id {
            continue;
        }
        // A later catalog cannot revoke an ordinary caller's retry. The
        // normal acceptance path still checks the exact payload and contents.
        if binding(&input.request).is_none() {
            let id = Operations::operation_id(actor, key);
            let owner = owner_name(&d.ops, &sha256_hex(key.as_bytes()));
            if let Some(intent) = d.ops.read_intent(&id)?
                && intent.payload == input.request
                && match d.ops.get(&owner)? {
                    Some((marker, _)) => marker == ORDINARY,
                    // Older ordinary operations predate owner markers.
                    None => d.ops.get(&d.ops.name(&id, PLAN))?.is_none(),
                }
            {
                return Ok(());
            }
        }
        if writer {
            if actor != slot.profile.principal
                || binding(&input.request) != Some(&slot.binding)
                || (d.ops.read_intent(op)?.is_none()
                    && d.ops.read_intent(&slot.binding.operation_id)?.is_some())
            {
                return Err(reserved());
            }
        } else {
            // The reader form may replay an already recorded plan, never take the key first.
            if actor != slot.profile.principal {
                return Err(reserved());
            }
            let create = d.ops.read_intent(op)?.ok_or_else(reserved)?;
            if binding(&create.payload) != Some(&slot.binding)
                || !slot.binding.recorded(&d.ops, &create)?
            {
                return Err(reserved());
            }
        }
    }
    Ok(())
}

/// Keep the potentially slow HTTPS observation off the Pending renewal loop.
/// This step only accepts SetReaders; approval, credentials and ARM are separate.
pub(super) fn record_reader(
    d: &Deployments,
    log: Option<&audit::Log>,
    op: &str,
) -> Result<(), ApiError> {
    let slot = d.dedicated_aca_profiles.get(op).ok_or_else(state_invalid)?;
    let create = load(d, op)?;
    let unbound = || {
        conflict(
            "reader_plan_unbound",
            "the dedicated pair must match the original Create and observed writer",
        )
    };
    if create.principal != slot.profile.principal || binding(&create.payload) != Some(&slot.binding)
    {
        return Err(unbound());
    }
    let reader = &slot.binding;
    let log = log.ok_or_else(|| internal("cannot audit the dedicated reader request"))?;
    if reader.check_recording(&d.ops, &create, Some(log))? {
        return Ok(());
    }
    let writer = bootstrap_writer::ready(
        d,
        op,
        &ReadyRequest {
            writer_app: slot.writer_resource.clone(),
            validator: d.ops.delivered(op)?.credential_id,
        },
    )?;
    let name = aca::bound_app_name(op, "writer").ok_or_else(state_invalid)?;
    let origin = format!(
        "https://{name}.internal.{}",
        reader.environment_default_domain
    );
    if writer["route"]["writer"] != origin || writer["proof"]["validation"] != "authenticated" {
        return Err(unbound());
    }
    let mut verified = bootstrap_writer::verified_reader_plan(
        d,
        op,
        &create.principal,
        slot.profile.reader.clone(),
        true,
    )?;
    let plan = &mut verified["reader_plan"];
    if plan["reader_operation_id"] != reader.operation_id
        || plan["expected_writer_projection"] != writer["secret_projection"]
        || !reserved_create(&d.objects.read()?.0, &create)
    {
        return Err(unbound());
    }
    let submission = serde_json::from_value(plan["submission"].take()).map_err(internal)?;
    accept_bound(
        d,
        &create.principal,
        Kind::SetReaders,
        Some(&create.tenant_id),
        submission,
        now(),
        Some(&create),
    )?;
    if !reader.check_recording(&d.ops, &create, Some(log))? {
        return Err(indeterminate());
    }
    Ok(())
}
