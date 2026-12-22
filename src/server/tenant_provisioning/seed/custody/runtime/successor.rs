//! Preview only. The original Create owns one app, not a second successor
//! name. Its installer configuration is never a disposable launch approval.
use super::*;
use crate::server::secret_projection::SecretProjection;
use crate::server::writer_authority::image::capacity::CapacityFile;

const SCHEMA: &str = "vlite.seed-successor-plan/1";
const CAPACITY: &str = "writer-image-capacity.json";

fn invalid() -> ApiError {
    conflict(
        "seed_successor_plan_unproven",
        "the reserved encrypted writer and its projected configuration must match the transfer",
    )
}

pub(in crate::server::tenant_provisioning) fn expected_projection(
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

    let hashes = reviewed(writer, policy, files)?;
    let projections: Vec<_> = references(op)
        .into_iter()
        .map(|(path, reference)| json!({"secretRef":reference,"path":path}))
        .collect();

    let args = launch_args()?;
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
        "schema":SCHEMA, "deployable":false,
        "blockers":["encrypted_capacity_unqualified","encrypted_disposable_startup_unsupported",
            "successor_secrets_undelivered","platform_admission_unproven"],
        "app_resource_id":app.resource, "config_digest":digest::config_digest(&body),
        "projection_sha256":hashes, "body":body
    }))
}

pub(in crate::server::tenant_provisioning) fn launch_args() -> Result<Value, ApiError> {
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
    Ok(args)
}

/// The six operation-bound mount references, in mount order. The policy and
/// capacity are fresh successor secrets; the installer's legacy archive
/// policy reference is never reused.
pub(in crate::server::tenant_provisioning) fn references(op: &str) -> [(&'static str, String); 6] {
    let fresh = |prefix: char, filename: &str| {
        let hash = sha256_hex(format!("vlite.seed-successor/1\0{op}\0{filename}").as_bytes());
        format!("{prefix}{}-g1", &hash[..16])
    };
    let [trust, verify, control, archive, (policy, _)] = layout(op);
    [
        trust,
        verify,
        control,
        archive,
        (policy, fresh('p', policy)),
        (CAPACITY, fresh('c', CAPACITY)),
    ]
}

/// The five reviewed digests: four bound runtime files and the successor
/// policy, which must govern exactly the bound archive.
fn reviewed(
    writer: &BoundWriter,
    policy: &backup_policy::Policy,
    files: &[FileProjection; 5],
) -> Result<serde_json::Map<String, Value>, ApiError> {
    if policy.target != writer.archive
        || policy.disposable_writer.is_none()
        || policy.validate().is_err()
    {
        return Err(invalid());
    }
    let mut hashes = serde_json::Map::new();
    for (file, (path, reference)) in files.iter().zip(layout(&writer.operation)) {
        if file.filename != path
            || file.secret_name != reference
            || (path == ARCHIVE && file.bytes != encode(&writer.archive)?)
            || (path == CONTROL && file.bytes != encode(&writer.control)?)
        {
            return Err(invalid());
        }
        let hash = if path == POLICY {
            sha256_hex(&encode(policy)?)
        } else {
            sha256_hex(&file.bytes)
        };
        hashes.insert(path.to_owned(), Value::String(hash));
    }
    Ok(hashes)
}

/// Pure: the six exact files for the original app's successor, in mount
/// order. `plan` is the trusted internal [`plan`] output; matching it is
/// consistency, not authorization. No IO and no credentials.
pub(in crate::server::tenant_provisioning) fn materialize(
    writer: &BoundWriter,
    policy: &backup_policy::Policy,
    files: &[FileProjection; 5],
    plan: &Value,
    capacity: &CapacityFile,
) -> Result<[FileProjection; 6], ApiError> {
    let op = &writer.operation;
    let refs = references(op);
    let body = &plan["body"];
    let identities = body
        .pointer("/identity/userAssignedIdentities")
        .and_then(Value::as_object);
    let volumes = body
        .pointer("/properties/template/volumes")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let name = &aca::seed_runtime_mount()["volumeName"];
    let mounted: Vec<_> = volumes.iter().filter(|v| v["name"] == *name).collect();
    let secrets: Vec<_> = refs
        .iter()
        .map(|(path, reference)| json!({"secretRef":reference,"path":path}))
        .collect();
    let expected = json!({"name":name,"storageType":"Secret","secrets":secrets});
    if plan["schema"] != SCHEMA
        || !plan["app_resource_id"]
            .as_str()
            .and_then(|id| id.rsplit_once('/'))
            .is_some_and(|(_, app)| aca::is_bound_app_name(op, app))
        || body["identity"]["type"] != "UserAssigned"
        || identities.is_none_or(|ids| ids.len() != 1)
        || plan["config_digest"] != digest::config_digest(body)
        || mounted.as_slice() != [&expected]
        || plan["projection_sha256"] != Value::Object(reviewed(writer, policy, files)?)
        || sha256_hex(capacity.bytes()) != capacity.file_sha256
    {
        return Err(invalid());
    }
    let mut bytes = [
        files[0].bytes.clone(),
        files[1].bytes.clone(),
        files[2].bytes.clone(),
        files[3].bytes.clone(),
        encode(policy)?,
        capacity.bytes().to_vec(),
    ];
    Ok(std::array::from_fn(|i| FileProjection {
        filename: refs[i].0,
        secret_name: refs[i].1.clone(),
        bytes: std::mem::take(&mut bytes[i]),
    }))
}
