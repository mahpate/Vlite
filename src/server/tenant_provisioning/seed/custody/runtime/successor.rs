//! Preview only. The original Create owns one app, not a second successor
//! name. Its installer configuration is never a disposable launch approval.
use super::*;
use crate::server::secret_projection::SecretProjection;

const CAPACITY: &str = "writer-image-capacity.json";

fn invalid() -> ApiError {
    conflict(
        "seed_successor_plan_unproven",
        "the reserved encrypted writer and its projected configuration must match the transfer",
    )
}

pub(in super::super) fn expected_projection(
    plan: &Value,
    deployment: &str,
    capacity_sha256: String,
) -> Result<Value, ApiError> {
    let (_, app) = plan["app_resource_id"]
        .as_str()
        .and_then(|id| id.rsplit_once('/'))
        .ok_or_else(invalid)?;
    // The five-file review is immutable. Only the derived mount report
    // includes the capacity file that was unknown at configuration review.
    let mut hashes = plan["projection_sha256"]
        .as_object()
        .ok_or_else(invalid)?
        .clone();
    if hashes
        .insert(CAPACITY.into(), Value::String(capacity_sha256))
        .is_some()
    {
        return Err(invalid());
    }
    SecretProjection::expected_writer(deployment, app, 1, &hashes).map_err(|_| invalid())
}

pub(in super::super) fn plan(
    intent: &Intent,
    profile: &aca::Profile,
    writer: &BoundWriter,
    policy: &backup_policy::Policy,
    files: &[FileProjection; 5],
) -> Result<Value, ApiError> {
    let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    else {
        return Err(invalid());
    };
    let op = &intent.operation_id;
    let deployment = target.deployment_id.as_deref().ok_or_else(invalid)?;
    if writer.operation != *op
        || writer.tenant != intent.tenant_id
        || policy.target != writer.archive
        || policy.disposable_writer.is_none()
        || policy.validate().is_err()
    {
        return Err(invalid());
    }
    profile.require_bound_creates(op)?;
    let original = profile.installer_body(op).ok_or_else(invalid)?;
    let app = profile
        .resources()
        .iter()
        .find(|r| r.app && r.ownership == aca::Ownership::Owned)
        .ok_or_else(invalid)?;
    let (_, name) = app.resource.rsplit_once('/').ok_or_else(invalid)?;
    let environments = delivery::environments(original);
    let [environment] = environments.as_slice() else {
        return Err(invalid());
    };
    let identity = target
        .writer_identities
        .iter()
        .find(|id| Some(&id.client_id) == writer.archive.client_id.as_ref())
        .filter(|id| !id.nil_client() && matches_identity(original, id))
        .ok_or_else(invalid)?;
    let key = aca::seed_key_reference(op)?;
    if profile.seed_key_version() != Some(&key) {
        return Err(invalid());
    }
    let (secret, _) = key.split_once('@').ok_or_else(invalid)?;
    let binding = aca::READER_PROJECTION_ENV
        .into_iter()
        .zip([deployment, name, "writer", "1"]);
    SecretProjection::declared(|key| {
        binding
            .clone()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_owned())
    })
    .map_err(|_| invalid())?
    .ok_or_else(invalid)?;
    let mut env: Vec<_> = binding.map(|(k, v)| json!({"name":k,"value":v})).collect();
    env.push(json!({"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":secret}));

    let mut hashes = serde_json::Map::new();
    let mut projections = Vec::new();
    let secret_name = |prefix: char, filename: &str| {
        let hash = sha256_hex(format!("vlite.seed-successor/1\0{op}\0{filename}").as_bytes());
        format!("{prefix}{}-g1", &hash[..16])
    };
    for (file, (path, reference)) in files.iter().zip(layout(op)) {
        if file.filename != path
            || file.secret_name != reference
            || (path == ARCHIVE && file.bytes != encode(&writer.archive)?)
            || (path == CONTROL && file.bytes != encode(&writer.control)?)
        {
            return Err(invalid());
        }
        // Do not reuse the installer's legacy archive policy or secret name.
        let (reference, hash) = if path == POLICY {
            (secret_name('p', path), sha256_hex(&encode(policy)?))
        } else {
            (reference, sha256_hex(&file.bytes))
        };
        hashes.insert(path.to_owned(), Value::String(hash));
        projections.push(json!({"secretRef":reference,"path":path}));
    }
    projections.push(json!({"secretRef":secret_name('c', CAPACITY),"path":CAPACITY}));

    let mut args = aca::seed_launch_args(true);
    let argv = args.as_array_mut().ok_or_else(invalid)?;
    argv.splice(
        ..1,
        [
            "--writer-profile",
            "disposable-v1",
            "--writer-image-root",
            "/data/writer-images",
            "--writer-image-capacity-file",
            "/run/vlite/writer-image-capacity.json",
        ]
        .map(Value::from),
    );
    argv.push(json!("--archive-before-ack"));
    let mut configuration = json!({
        "activeRevisionsMode":"Single",
        "ingress":{"external":false,"targetPort":8080,"allowInsecure":false}
    });
    if let Some(entries) = original.pointer("/properties/configuration/registries") {
        configuration["registries"] = entries.clone();
    }
    let main = &original["properties"]["template"]["containers"][0];
    let body = json!({
        "location":original["location"].as_str().ok_or_else(invalid)?,
        "identity":{"type":"UserAssigned","userAssignedIdentities":{(&identity.resource_id):{}}},
        "properties":{
            "managedEnvironmentId":environment,
            "configuration":configuration,
            "template":{
                "scale":{"minReplicas":1,"maxReplicas":1},
                "containers":[{
                    "name":"vlite","image":main["image"],"command":["/usr/local/bin/vlite-server"],
                    "args":args,"env":env,
                    "resources":{"cpu":main["resources"]["cpu"],"memory":main["resources"]["memory"]},
                    "volumeMounts":[{"volumeName":"data","mountPath":aca::READER_DATA_MOUNT},
                        aca::seed_token_mount(), aca::seed_runtime_mount()]
                }],
                "volumes":[{"name":"data","storageType":"EmptyDir"},
                    aca::seed_token_volume(op).ok_or_else(invalid)?,
                    {"name":aca::seed_runtime_mount()["volumeName"],"storageType":"Secret","secrets":projections}]
            }
        }
    });
    Ok(json!({
        "schema":"vlite.seed-successor-plan/1", "deployable":false,
        "blockers":["encrypted_capacity_unqualified","encrypted_disposable_startup_unsupported",
            "successor_secrets_undelivered","platform_admission_unproven"],
        "app_resource_id":app.resource, "config_digest":digest::config_digest(&body),
        "projection_sha256":hashes, "body":body
    }))
}
