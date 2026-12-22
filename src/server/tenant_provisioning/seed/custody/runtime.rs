//! Nonsecret config for an encrypted installer or its disposable successor.
//! Pure rendering is separate from custody, which pins the public bundle
//! for both roles in the operation store.
use super::*;
use crate::server::cloud_backup::{AuthMode, Target};
use crate::server::tenant_provisioning::{
    archive_target,
    reader_inputs::{FileKind, Identity, ProjectedFile},
};
use crate::server::{backup_policy, control_state, gateway_trust, principal_envelope};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

pub(in crate::server::tenant_provisioning) mod successor;

const TRUST: &str = "trust.json";
pub(super) const VERIFY: &str = "public-keys.json";
const READER_TRUST: &str = "reader-trust.json";
const CONTROL: &str = "control-target.json";
pub(super) const ARCHIVE: &str = "archive-target.json";
const POLICY: &str = "archive-policy.json";

pub(in crate::server::tenant_provisioning) const CONTROL_OBJECT: &str = "control/projection.json";
pub(in crate::server::tenant_provisioning) const S_CTL_MS: u64 = 10_000;
pub(in crate::server::tenant_provisioning) const POLL_MS: u64 = 1_000;
pub(in crate::server::tenant_provisioning) const SKEW_MS: u64 = 1_000;
pub(in crate::server::tenant_provisioning) const MAX_LIFETIME_MS: u64 = 60_000;
pub(in crate::server::tenant_provisioning) const PROPAGATION_MS: u64 = 5_000;

pub(in crate::server::tenant_provisioning) fn audience(tenant: &str) -> String {
    format!("backend-{tenant}")
}

pub(in crate::server::tenant_provisioning) const MOUNT: &str = "/run/vlite";
const FILES: [&str; 5] = [TRUST, VERIFY, CONTROL, ARCHIVE, POLICY];

pub(in crate::server::tenant_provisioning) fn layout(
    operation: &str,
) -> [(&'static str, String); 5] {
    FILES.map(|filename| {
        let digest =
            sha256_hex(format!("vlite.seed-runtime/1\0{operation}\0{filename}").as_bytes());
        (filename, format!("r{}-g1", &digest[..16]))
    })
}

/// One file relative to `MOUNT`, and its operation-bound ACA secret name.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct FileProjection {
    pub(in crate::server::tenant_provisioning) filename: &'static str,
    pub(in crate::server::tenant_provisioning) secret_name: String,
    pub(in crate::server::tenant_provisioning) bytes: Vec<u8>,
}

/// Trusted operator inputs, independent of the retained writer app JSON.
/// The projection publisher must use the same audience and object.
pub(in crate::server::tenant_provisioning) struct OperatorTrust<'a> {
    pub(in crate::server::tenant_provisioning) gateway_public_bundle: &'a [u8],
    pub(in crate::server::tenant_provisioning) audience: &'a str,
    pub(in crate::server::tenant_provisioning) control_object: &'a str,
    pub(in crate::server::tenant_provisioning) s_ctl_ms: u64,
    pub(in crate::server::tenant_provisioning) poll_interval_ms: u64,
    pub(in crate::server::tenant_provisioning) skew_ms: u64,
    pub(in crate::server::tenant_provisioning) max_lifetime_ms: u64,
    pub(in crate::server::tenant_provisioning) readiness_propagation_ms: u64,
}

pub(in crate::server::tenant_provisioning) struct BoundWriter {
    operation: String,
    tenant: String,
    pub(super) archive: Target,
    pub(super) control: Target,
}

fn refused(detail: &'static str) -> ApiError {
    conflict("seed_runtime_config_unproven", detail)
}

impl Directory {
    pub(super) fn writer_files(
        &self,
        ops: &Operations,
        writer: &BoundWriter,
    ) -> Result<[FileProjection; 5], ApiError> {
        self.runtime_files(ops, writer, true)
    }

    /// Planning may use existing custody, never establish or repair it.
    pub(in crate::server::tenant_provisioning) fn recorded_files(
        &self,
        ops: &Operations,
        writer: &BoundWriter,
    ) -> Result<[FileProjection; 5], ApiError> {
        self.runtime_files(ops, writer, false)
    }

    fn runtime_files(
        &self,
        ops: &Operations,
        writer: &BoundWriter,
        provision: bool,
    ) -> Result<[FileProjection; 5], ApiError> {
        let invalid = || {
            refused(
                "one verified tenant-gateway-public.json is required in the locked admin directory",
            )
        };
        let file = open_unfollowed(&self.path.join("tenant-gateway-public.json"), false)
            .map_err(|_| invalid())?;
        let info = facts(&file).map_err(|_| invalid())?;
        let meta = file.metadata().map_err(|_| invalid())?;
        if !meta.is_file()
            || info.links != 1
            || info.private != Some(true)
            || meta.len() > gateway_trust::MAX_CONFIG_BYTES
        {
            return Err(invalid());
        }
        let mut bundle = Vec::new();
        file.take(gateway_trust::MAX_CONFIG_BYTES + 1)
            .read_to_end(&mut bundle)
            .map_err(|_| invalid())?;
        if bundle.len() as u64 != meta.len() {
            return Err(invalid());
        }
        let trust = OperatorTrust {
            gateway_public_bundle: &bundle,
            audience: &audience(writer.tenant()),
            control_object: CONTROL_OBJECT,
            s_ctl_ms: S_CTL_MS,
            poll_interval_ms: POLL_MS,
            skew_ms: SKEW_MS,
            max_lifetime_ms: MAX_LIFETIME_MS,
            readiness_propagation_ms: PROPAGATION_MS,
        };
        let signer = if provision {
            self.validator(ops, writer.tenant())?
        } else {
            self.recorded_validator(ops, writer.tenant())?
        };
        let files = writer.generate(&trust, &signer)?;
        // Either the paired submission or a concurrent first delivery can
        // render first. Only the same public bundle may win both paths.
        let bundle = files
            .iter()
            .find(|file| file.filename == VERIFY)
            .ok_or_else(|| refused("missing public verification bundle"))?;
        let name = ops.name(&writer.operation, READER_TRUST);
        let record = trust_record(&writer.operation, writer.tenant(), &bundle.bytes)?;
        if !(provision && ops.create(&name, &record)?)
            && ops.get(&name)?.ok_or_else(indeterminate)?.0 != record
        {
            return Err(trust_mismatch());
        }
        Ok(files)
    }
}

fn trust_record(operation: &str, tenant: &str, bundle: &[u8]) -> Result<Vec<u8>, ApiError> {
    encode(&json!({
        "schema": "vlite.reader-trust/1",
        "operation_id": operation,
        "tenant_id": tenant,
        "sha256": sha256_hex(bundle),
    }))
}

fn trust_mismatch() -> ApiError {
    conflict(
        "reader_trust_mismatch",
        "the public verification bundle does not match the one bound to this create",
    )
}

/// A reader may verify the writer's pin, never establish or repair it.
pub(super) fn verify_reader_trust(
    ops: &Operations,
    create: &Intent,
    files: &[ProjectedFile],
) -> Result<(), ApiError> {
    let file = files
        .iter()
        .find(|file| file.kind == FileKind::PublicKeyBundle)
        .ok_or_else(trust_mismatch)?;
    // Reader delivery hashes sorted JSON. Reconstruct the writer's typed
    // encoding without changing the approved bytes sent to the reader.
    let bundle: Bundle = serde_json::from_slice(&file.bytes).map_err(|_| trust_mismatch())?;
    let op = &create.operation_id;
    let expected = trust_record(op, &create.tenant_id, &encode(&bundle)?)?;
    if !ops
        .get(&ops.name(op, READER_TRUST))?
        .is_some_and(|(record, _)| record == expected)
    {
        return Err(trust_mismatch());
    }
    Ok(())
}

/// Re-read the authenticated create and archive binding via the supplied
/// operations store. `identity` is the writer's trusted resource/client ID
/// pair. Matching the retained declaration proves neither RBAC nor runtime
/// identity.
pub(in crate::server::tenant_provisioning) fn bind(
    ops: &Operations,
    operation: &str,
    identity: &Identity,
) -> Result<BoundWriter, ApiError> {
    if !is_hex(operation, 32) {
        return Err(refused("a valid create operation ID is required"));
    }
    let loaded = ops.load(operation)?;
    let profile = aca::Profile::resolve(&loaded)?;
    if profile.seed_key_version().is_none() {
        return Err(refused("an encrypted create is required"));
    }
    let archive = archive_target::writer(ops, &loaded, &profile)?;
    if !matches!(&loaded.intent.payload, Payload::Create {
        archive_target: Some(target), ..
    } if target.valid() && is_hex(&archive.tenant_id, 32))
    {
        return Err(refused("unsupported bound archive or control target"));
    }
    let body = profile
        .resources()
        .iter()
        .find(|app| app.app && app.ownership == aca::Ownership::Owned)
        .and_then(|app| profile.bodies().get(&app.resource))
        .filter(|body| aca::seed_install_operation(body).as_deref() == Some(operation))
        .ok_or_else(|| refused("the exact seeded installer launch is required"))?;
    if !matches_identity(body, identity)
        || !archive.writer_identities.iter().any(|bound| {
            bound
                .resource_id
                .eq_ignore_ascii_case(&identity.resource_id)
                && bound.client_id == identity.client_id
        })
    {
        return Err(refused(
            "the writer must declare exactly the bound managed identity",
        ));
    }
    let control = archive
        .control_projection
        .ok_or_else(|| refused("a distinct bound tenant control projection is required"))?;
    let archive_target = Target {
        account: archive.account,
        container: archive.container,
        coordination_container: archive.coordination_container,
        prefix: archive.prefix,
        endpoint: None,
        auth: AuthMode::ManagedIdentity,
        client_id: Some(identity.client_id.clone()),
    };
    let control = Target {
        account: control.account,
        container: control.container,
        coordination_container: control.coordination_container,
        prefix: control.prefix,
        ..archive_target.clone()
    };
    Ok(BoundWriter {
        operation: loaded.intent.operation_id,
        tenant: archive.tenant_id,
        archive: archive_target,
        control,
    })
}

pub(in crate::server::tenant_provisioning) fn matches_identity(
    body: &Value,
    identity: &Identity,
) -> bool {
    let expected = json!({"identity": {"type": "UserAssigned",
        "userAssignedIdentities": { (&identity.resource_id): {} }}});
    let declared = body
        .pointer("/identity/userAssignedIdentities")
        .and_then(Value::as_object);
    identity.valid()
        && !aca::identity_drift(Some(&expected), body)
        && aca::image_registry_matches(body, &identity.resource_id)
        && declared.is_some_and(|ids| {
            ids.len() == 1
                && ids
                    .values()
                    .all(|value| value.as_object().is_some_and(|v| v.is_empty()))
        })
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema_version: u32,
    delivery_generation: u64,
    keys: Vec<PublicKey>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicKey {
    kid: String,
    public_key: String,
}

impl BoundWriter {
    pub(in crate::server::tenant_provisioning) fn tenant(&self) -> &str {
        &self.tenant
    }

    /// Render exactly the five nonsecret files; token, install bundle and DB
    /// key delivery remain separate. The validator must come from private
    /// custody for this tenant. Only its public key enters the projection.
    pub(in crate::server::tenant_provisioning) fn generate(
        &self,
        trust: &OperatorTrust<'_>,
        validator: &validator::Automatic,
    ) -> Result<[FileProjection; 5], ApiError> {
        let invalid_trust = || refused("unsupported operator trust settings");
        if trust.audience.is_empty()
            || trust.audience.len() > 2048
            || trust.audience.chars().any(char::is_control)
            || !control_state::valid_object_name(trust.control_object)
            || trust.poll_interval_ms == 0
            || trust.poll_interval_ms >= trust.s_ctl_ms
            || trust.max_lifetime_ms == 0
            || [
                trust.s_ctl_ms,
                trust.skew_ms,
                trust.max_lifetime_ms,
                trust.readiness_propagation_ms,
            ]
            .into_iter()
            .any(|v| v > gateway_trust::MAX_MS)
        {
            return Err(invalid_trust());
        }
        let signer = &validator.signer;
        let kid = ValidatorSigner::kid_for(&self.tenant);
        if signer.signer.metadata().active_kid != kid
            || signer.lifetime_ms == 0
            || signer.lifetime_ms > trust.max_lifetime_ms
        {
            return Err(refused(
                "the custody validator is not usable for this tenant and trust lifetime",
            ));
        }

        let invalid_bundle = || {
            refused(
                "one distinct operator gateway public key is required alongside the custody validator",
            )
        };
        if trust.gateway_public_bundle.len() as u64 > gateway_trust::MAX_CONFIG_BYTES {
            return Err(invalid_bundle());
        }
        let mut bundle: Bundle =
            serde_json::from_slice(trust.gateway_public_bundle).map_err(|_| invalid_bundle())?;
        // The runtime accepts at most two keys. Do not silently drop any
        // gateway rotation key or accept a gateway key under a validator ID.
        let [gateway] = bundle.keys.as_slice() else {
            return Err(invalid_bundle());
        };
        let public_key = URL_SAFE_NO_PAD.encode(signer.signer.public_key());
        if gateway.kid.starts_with("validator-") || gateway.public_key == public_key {
            return Err(invalid_bundle());
        }
        bundle.keys.push(PublicKey { kid, public_key });
        let bundle = encode(&bundle)?;
        principal_envelope::Verifier::from_bundle(
            &bundle,
            principal_envelope::Policy {
                audience: trust.audience.into(),
                tenant: None,
                skew_ms: trust.skew_ms,
                max_lifetime_ms: trust.max_lifetime_ms,
                minimum_generation: 1,
            },
        )
        .map_err(|_| invalid_bundle())?;

        let trust_file = json!({
            "audience": trust.audience,
            "public_key_bundle_file": format!("{MOUNT}/{VERIFY}"),
            "control_projection": {
                "tenant": self.tenant,
                "store": {"target_file": format!("{MOUNT}/{CONTROL}"), "object": trust.control_object}
            },
            "s_ctl_ms": trust.s_ctl_ms,
            "poll_interval_ms": trust.poll_interval_ms,
            "skew_ms": trust.skew_ms,
            "max_lifetime_ms": trust.max_lifetime_ms,
            "readiness_propagation_ms": trust.readiness_propagation_ms,
        });
        // Match the legacy HA template's defaults without enabling deletion.
        let policy = backup_policy::Policy {
            target: self.archive.clone(),
            enabled: true,
            interval_secs: 3600,
            retention_enabled: false,
            keep_sets: backup_policy::MIN_KEEP_SETS,
            keep_days: backup_policy::MIN_KEEP_DAYS,
            orphan_grace_hours: 24,
            drill_every: 24,
            archive: Some(backup_policy::ArchivePolicy {
                enabled: true,
                interval_secs: 300,
            }),
            disposable_writer: None,
        };
        policy
            .validate()
            .map_err(|_| refused("unsupported legacy writer archive policy"))?;

        let mut contents = [
            encode(&trust_file)?,
            bundle,
            encode(&self.control)?,
            encode(&self.archive)?,
            encode(&policy)?,
        ];
        let names = layout(&self.operation);
        Ok(std::array::from_fn(|i| FileProjection {
            filename: names[i].0,
            secret_name: names[i].1.clone(),
            bytes: std::mem::take(&mut contents[i]),
        }))
    }
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>, ApiError> {
    serde_json::to_vec(value).map_err(|_| refused("could not encode the runtime projection"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::Memory;
    use crate::server::principal_envelope::tests::{public_bundle, signer};
    use crate::server::tenant_provisioning::seed_tests;
    use crate::server::writer_authority::image::capacity::CapacityFile;

    fn accepted(
        name: &str,
        target: archive_target::ArchiveTarget,
        installer: bool,
        declare_identity: bool,
    ) -> (Operations, String) {
        let op = Operations::operation_id("admin", name);
        let secret = aca::seed_key_reference(&op).unwrap();
        let app = format!(
            "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{}",
            aca::bound_app_name(&op, "writer").unwrap()
        );
        let mut profile = json!({
            "resources": [{"id": app, "ownership": "owned", "body": {
                "location": "westus2",
                "properties": {
                    "environmentId": "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env",
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {
                        "containers": [{
                            "name": "vlite", "resources": {"cpu": 0.5, "memory": "1Gi"},
                            "image": format!("example.azurecr.io/vlite@sha256:{}", "0".repeat(64)),
                        }],
                        "scale": {"minReplicas": 1, "maxReplicas": 1},
                    },
                },
            }}],
            "seed_configuration": {"dimensions": 3,
                "encryption": {"mode": "secret_reference", "secretRef": secret}},
        });
        if declare_identity {
            profile["resources"][0]["body"]["identity"] = json!({
                "type": "UserAssigned",
                "userAssignedIdentities": { (&target.writer_identities[0].resource_id): {} },
            });
        }
        seed_tests::create::launch(&mut profile);
        if installer {
            seed_tests::create::installer_for(&mut profile, &op);
        }
        let bytes = serde_json::to_vec(&profile).unwrap();
        let init = br#"{"mode":"empty"}"#;
        let ops = Operations::new(Arc::new(Memory::default()), "ops");
        let create = Payload::Create {
            name: "contoso".into(),
            max_vectors: None,
            writer_profile: sha256_hex(&bytes),
            initialization: sha256_hex(init),
            resources: vec![app],
            secret_versions: vec![secret],
            archive_target: Some(target),
        };
        let intent = ops
            .accept("admin", name, &create, &[bytes, init.to_vec()], 0)
            .unwrap()
            .intent;
        assert_eq!(intent.operation_id, op);
        (ops, op)
    }

    fn validator(tenant: &str) -> validator::Automatic {
        validator::Automatic {
            signer: ValidatorSigner {
                signer: signer(&ValidatorSigner::kid_for(tenant), 9),
                lifetime_ms: 60_000,
                required: false,
            },
            public: Value::Null,
        }
    }

    fn trust(bundle: &[u8]) -> OperatorTrust<'_> {
        OperatorTrust {
            gateway_public_bundle: bundle,
            audience: "contoso-writer",
            control_object: "control/projection.json",
            s_ctl_ms: 5_000,
            poll_interval_ms: 1_000,
            skew_ms: 1_000,
            max_lifetime_ms: 60_000,
            readiness_propagation_ms: 0,
        }
    }

    #[test]
    fn successor_is_the_reserved_writer_with_a_fresh_local_image_and_pinned_policy() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("successor", target, true, true);
        let loaded = ops.load(&op).unwrap();
        let profile = aca::Profile::resolve(&loaded).unwrap();
        let writer = bind(&ops, &op, &identity).unwrap();
        let bundle = public_bundle(&[&signer("gateway", 8)], 1);
        let files = writer
            .generate(&trust(&bundle), &validator(writer.tenant()))
            .unwrap();
        let mut policy: backup_policy::Policy = serde_json::from_slice(&files[4].bytes).unwrap();
        policy.drill_every = 0;
        policy.disposable_writer = Some(backup_policy::DisposableWriterPolicy {
            max_unarchived_commits: 8,
            max_unarchived_bytes: 1 << 20,
        });
        let render = |policy: &backup_policy::Policy, files: &[FileProjection; 5]| {
            successor::plan(&loaded.intent, &profile, &writer, policy, files)
        };
        let plan = render(&policy, &files).unwrap();
        assert_eq!(plan, render(&policy, &files).unwrap());
        let body = &plan["body"];
        let original = profile.installer_body(&op).unwrap();
        assert_eq!(plan["app_resource_id"], profile.resources()[0].resource);
        assert_eq!(plan["deployable"], false);
        assert_eq!(plan["config_digest"], digest::config_digest(body));
        assert_eq!(body["identity"], original["identity"]);
        let template = &body["properties"]["template"];
        assert!(template.get("initContainers").is_none());
        assert_eq!(template["scale"], json!({"minReplicas":1,"maxReplicas":1}));
        assert_eq!(template["volumes"][0]["storageType"], "EmptyDir");
        let container = &template["containers"][0];
        assert_eq!(
            container["image"],
            original["properties"]["template"]["containers"][0]["image"]
        );
        assert_eq!(container["args"][1], "disposable-v1");
        assert_eq!(container["args"][3], "/data/writer-images");
        assert_eq!(
            container["args"].as_array().unwrap().last().unwrap(),
            "--archive-before-ack"
        );
        assert_eq!(
            container["env"][4],
            original["properties"]["template"]["containers"][0]["env"][0]
        );
        assert_eq!(template["volumes"][1], aca::seed_token_volume(&op).unwrap());
        let config = &template["volumes"][2]["secrets"];
        assert_eq!(config.as_array().unwrap().len(), 6);
        assert_eq!(config[5]["path"], "writer-image-capacity.json");
        let hashes = &plan["projection_sha256"];
        assert_eq!(hashes.as_object().unwrap().len(), 5);
        for file in &files[..4] {
            assert_eq!(hashes[file.filename], sha256_hex(&file.bytes));
        }
        assert_eq!(
            hashes[POLICY],
            sha256_hex(&serde_json::to_vec(&policy).unwrap())
        );
        assert_ne!(hashes[POLICY], sha256_hex(&files[4].bytes));
        let text = plan.to_string();
        for forbidden in [
            "AzureFile",
            "seed-install",
            "vectors.vlite",
            "public_key\"",
            "create-if-missing",
        ] {
            assert!(!text.contains(forbidden), "{forbidden}");
        }
        let mut foreign = policy.clone();
        foreign.target.prefix.push_str("other/");
        assert!(render(&foreign, &files).is_err());
        foreign = policy.clone();
        foreign.disposable_writer = None;
        assert!(render(&foreign, &files).is_err());
        let mut changed = files;
        changed[3].bytes.push(b' ');
        assert!(render(&policy, &changed).is_err());
    }

    fn disposable(files: &[FileProjection; 5]) -> backup_policy::Policy {
        let mut policy: backup_policy::Policy = serde_json::from_slice(&files[4].bytes).unwrap();
        policy.drill_every = 0;
        policy.disposable_writer = Some(backup_policy::DisposableWriterPolicy {
            max_unarchived_commits: 8,
            max_unarchived_bytes: 1 << 20,
        });
        policy
    }

    fn capacity() -> CapacityFile {
        let mut bytes = serde_json::to_vec(&json!({
            "schema": "vlite.writer-image-capacity/1", "writer_profile": "disposable-v1",
            "measurement_profile_id": "aca-emptydir-v1", "measurement_sha256": "a".repeat(64),
            "platform": {"os": "linux", "architecture": "x86_64", "filesystem": "ext4",
                "binary_sha256": "b".repeat(64)},
            "budget_bytes": 1 << 30, "overhead_bytes": 1 << 20, "free_reserve_bytes": 1 << 20,
            "restore_envelope": {"max_database_bytes": 1 << 20, "max_bundle_bytes": 1 << 20,
                "max_replay_segment_bytes": 1 << 20, "max_restored_bytes": 1 << 21,
                "additional_peak_bytes": 1 << 20, "additional_peak_inodes": 64},
        }))
        .unwrap();
        bytes.push(b'\n');
        CapacityFile::parse(&bytes).unwrap()
    }

    #[test]
    fn successor_materializes_exactly_the_reviewed_six_files() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("materialize", target, true, true);
        let loaded = ops.load(&op).unwrap();
        let profile = aca::Profile::resolve(&loaded).unwrap();
        let writer = bind(&ops, &op, &identity).unwrap();
        let bundle = public_bundle(&[&signer("gateway", 8)], 1);
        let files = writer
            .generate(&trust(&bundle), &validator(writer.tenant()))
            .unwrap();
        let policy = disposable(&files);
        let plan = successor::plan(&loaded.intent, &profile, &writer, &policy, &files).unwrap();
        let capacity = capacity();
        let made = successor::materialize(&writer, &policy, &files, &plan, &capacity).unwrap();
        assert_eq!(
            made,
            successor::materialize(&writer, &policy, &files, &plan, &capacity).unwrap()
        );
        let secrets = &plan["body"]["properties"]["template"]["volumes"][2]["secrets"];
        assert_eq!(secrets.as_array().unwrap().len(), 6);
        for (i, file) in made.iter().enumerate() {
            assert_eq!(
                secrets[i],
                json!({"secretRef": file.secret_name, "path": file.filename})
            );
            assert!(aca::secret_name(&file.secret_name));
        }
        assert_eq!(made[..4], files[..4]);
        assert_ne!(made[4].secret_name, files[4].secret_name);
        assert_eq!(made[4].bytes, serde_json::to_vec(&policy).unwrap());
        let hashes = plan["projection_sha256"].as_object().unwrap();
        assert_eq!(hashes.len(), 5);
        for file in &made[..5] {
            assert_eq!(hashes[file.filename], sha256_hex(&file.bytes));
        }
        assert_eq!(made[5].filename, "writer-image-capacity.json");
        assert_eq!(made[5].bytes, capacity.bytes());
        assert!(made[5].bytes.ends_with(b"}\n"));
        assert_eq!(sha256_hex(&made[5].bytes), capacity.file_sha256);
        let Payload::Create {
            archive_target: Some(bound),
            ..
        } = &loaded.intent.payload
        else {
            unreachable!()
        };
        successor::expected_projection(
            &plan,
            bound.deployment_id.as_deref().unwrap(),
            sha256_hex(&made[5].bytes),
        )
        .unwrap();

        let refused = |policy: &backup_policy::Policy,
                       files: &[FileProjection; 5],
                       plan: &Value,
                       capacity: &CapacityFile| {
            let err = successor::materialize(&writer, policy, files, plan, capacity).unwrap_err();
            assert_eq!(err.code, "seed_successor_plan_unproven");
        };
        // Malformed or reordered references, even with a recomputed digest.
        let edited = |edit: &dyn Fn(&mut Value)| {
            let mut plan = plan.clone();
            edit(&mut plan);
            plan["config_digest"] = json!(digest::config_digest(&plan["body"]));
            plan
        };
        let legacy = files[4].secret_name.clone();
        let volumes = "/body/properties/template/volumes";
        for bad in [
            edited(&|p| {
                p.pointer_mut(volumes).unwrap()[2]["secrets"][4]["secretRef"] = json!(legacy)
            }),
            edited(&|p| {
                p.pointer_mut(volumes).unwrap()[2]["secrets"]
                    .as_array_mut()
                    .unwrap()
                    .swap(0, 1)
            }),
            edited(&|p| {
                p.pointer_mut(volumes).unwrap()[2]["secrets"]
                    .as_array_mut()
                    .unwrap()
                    .pop()
                    .map(drop)
                    .unwrap()
            }),
            edited(&|p| {
                let extra = json!({"secretRef": legacy, "path": "extra.json"});
                p.pointer_mut(volumes).unwrap()[2]["secrets"]
                    .as_array_mut()
                    .unwrap()
                    .push(extra);
            }),
            edited(&|p| {
                let copy = p.pointer(volumes).unwrap()[2].clone();
                p.pointer_mut(volumes)
                    .unwrap()
                    .as_array_mut()
                    .unwrap()
                    .push(copy);
            }),
            edited(&|p| p["body"]["identity"]["type"] = json!("SystemAssigned")),
            edited(&|p| p["schema"] = json!("vlite.seed-successor-plan/2")),
            edited(&|p| p["app_resource_id"] = json!("/apps/writer-0000000000000000")),
            edited(&|p| p["projection_sha256"]["extra.json"] = json!("0".repeat(64))),
            edited(&|p| {
                p["projection_sha256"]
                    .as_object_mut()
                    .unwrap()
                    .remove(POLICY)
                    .map(drop)
                    .unwrap()
            }),
            edited(&|p| p["projection_sha256"][TRUST] = json!("0".repeat(64))),
            {
                let mut changed = plan.clone();
                changed["body"]["location"] = json!("eastus");
                changed
            },
            Value::Null,
        ] {
            refused(&policy, &files, &bad, &capacity);
        }
        // Approved files, policy and operation must be the reviewed ones.
        for i in 0..5 {
            let mut changed = writer
                .generate(&trust(&bundle), &validator(writer.tenant()))
                .unwrap();
            changed[i].bytes.push(b' ');
            if i == 4 {
                // The legacy installer policy is never projected; the typed
                // successor policy replaces it.
                let made = successor::materialize(&writer, &policy, &changed, &plan, &capacity);
                assert_eq!(made.unwrap()[4].bytes, serde_json::to_vec(&policy).unwrap());
            } else {
                refused(&policy, &changed, &plan, &capacity);
            }
            changed[i].bytes.pop();
            changed[i].secret_name.push('x');
            refused(&policy, &changed, &plan, &capacity);
        }
        let mut other = policy.clone();
        other.interval_secs = 1800;
        refused(&other, &files, &plan, &capacity);
        other = policy.clone();
        other.target.prefix.push_str("other/");
        refused(&other, &files, &plan, &capacity);
        other = policy.clone();
        other.disposable_writer = None;
        refused(&other, &files, &plan, &capacity);
        let target = archive_target::tests::linked(1);
        let (other_ops, other_op) = accepted("materialize-other", target, true, true);
        let foreign = bind(&other_ops, &other_op, &identity).unwrap();
        let foreign_files = foreign
            .generate(&trust(&bundle), &validator(foreign.tenant()))
            .unwrap();
        let foreign_policy = disposable(&foreign_files);
        assert!(
            successor::materialize(&foreign, &foreign_policy, &foreign_files, &plan, &capacity)
                .is_err()
        );
        assert!(successor::materialize(&foreign, &policy, &files, &plan, &capacity).is_err());
        // The typed capacity must hash to its own exact bytes.
        let mut altered = capacity.clone();
        altered.file_sha256 = "0".repeat(64);
        refused(&policy, &files, &plan, &altered);
        altered.file_sha256 = sha256_hex(altered.bytes().trim_ascii_end());
        refused(&policy, &files, &plan, &altered);
    }

    #[test]
    fn installer_registry_uses_only_the_bound_writer_identity_and_image() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("registry", target, true, true);
        let profile = aca::Profile::resolve(&ops.load(&op).unwrap()).unwrap();
        let mut body = profile.installer_body(&op).unwrap().clone();
        assert!(matches_identity(&body, &identity));
        let registry = json!({"server":"example.azurecr.io","identity":identity.resource_id});
        body["properties"]["configuration"]["registries"] = json!([registry]);
        assert!(matches_identity(&body, &identity));
        for bad in [
            json!([{"server":"other.azurecr.io","identity":identity.resource_id}]),
            json!([{"server":"example.azurecr.io","identity":"system"}]),
            json!([{"server":"example.azurecr.io","identity":identity.resource_id,"username":"user"}]),
            json!([registry, registry]),
            Value::Null,
        ] {
            body["properties"]["configuration"]["registries"] = bad;
            assert!(!matches_identity(&body, &identity));
        }
        body["properties"]["configuration"]["registries"] = json!([registry]);
        body["properties"]["configuration"]["Registries"] = json!([]);
        assert!(!matches_identity(&body, &identity));
    }

    #[test]
    fn reader_cannot_establish_or_change_the_writers_verification_keys() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("reader-trust", target, true, true);
        let writer = bind(&ops, &op, &identity).unwrap();
        let create = ops.load(&op).unwrap().intent;
        let validator = validator(writer.tenant());
        let render = |key, generation| {
            let bundle = public_bundle(&[&signer("gateway", key)], generation);
            let files = writer.generate(&trust(&bundle), &validator).unwrap();
            files[1].bytes.clone()
        };
        let check = |bytes: &[u8]| {
            let sorted: Value = serde_json::from_slice(bytes).unwrap();
            let file = ProjectedFile {
                path: format!("{MOUNT}/{VERIFY}"),
                kind: FileKind::PublicKeyBundle,
                bytes: encode(&sorted).unwrap(),
            };
            verify_reader_trust(&ops, &create, &[file])
        };
        let original = render(8, 5);
        assert_eq!(check(&original).unwrap_err().code, "reader_trust_mismatch");
        let record = trust_record(&op, writer.tenant(), &original).unwrap();
        assert!(ops.create(&ops.name(&op, READER_TRUST), &record).unwrap());
        check(&original).unwrap();
        for different in [render(7, 5), render(8, 6)] {
            assert_eq!(check(&different).unwrap_err().code, "reader_trust_mismatch");
        }
        check(&original).unwrap();
    }

    #[test]
    fn exact_mount_files_load_and_use_the_bound_identity_and_both_public_keys() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("render-runtime", target, true, true);
        let writer = bind(&ops, &op, &identity).unwrap();
        let gateway = signer("gateway", 8);
        let verifier_bytes = public_bundle(&[&gateway], 5);
        let operator = trust(&verifier_bytes);
        let validator = validator(writer.tenant());
        let files = writer.generate(&operator, &validator).unwrap();
        assert_eq!(files, writer.generate(&operator, &validator).unwrap());
        let mut names = BTreeSet::new();
        let dir = seed_tests::private_dir();
        for file in &files {
            assert!(aca::secret_name(&file.secret_name));
            assert!(names.insert(&file.secret_name));
            std::fs::write(dir.path().join(file.filename), &file.bytes).unwrap();
        }
        assert_eq!(
            files.each_ref().map(|file| file.filename),
            [TRUST, VERIFY, CONTROL, ARCHIVE, POLICY]
        );
        let mut trust_file: Value = serde_json::from_slice(&files[0].bytes).unwrap();
        assert_eq!(
            trust_file["public_key_bundle_file"],
            "/run/vlite/public-keys.json"
        );
        assert_eq!(
            trust_file["control_projection"]["store"]["target_file"],
            "/run/vlite/control-target.json"
        );
        assert!(trust_file.get("control_state").is_none());
        // Only the bundle path must resolve locally for the actual trust loader.
        trust_file["public_key_bundle_file"] = json!(dir.path().join(VERIFY));
        std::fs::write(dir.path().join(TRUST), encode(&trust_file).unwrap()).unwrap();
        let parsed = gateway_trust::GatewayTrustConfig::read(&dir.path().join(TRUST)).unwrap();
        let (audience, source, tenant, staleness) = parsed.projection().unwrap();
        assert_eq!(
            (audience, tenant, staleness),
            (operator.audience, writer.tenant(), 5_000)
        );
        assert_eq!(source.object, operator.control_object);
        assert!(source.shared_key_file.is_none());

        assert_eq!(
            serde_json::from_slice::<Value>(&files[1].bytes).unwrap(),
            serde_json::from_slice::<Value>(&public_bundle(
                &[&gateway, &validator.signer.signer],
                5,
            ))
            .unwrap()
        );
        for filename in [ARCHIVE, CONTROL] {
            let client =
                crate::server::cloud_recovery::target_client_id(&dir.path().join(filename))
                    .unwrap();
            assert_eq!(client.as_deref(), Some(identity.client_id.as_str()));
        }
        let control: Target = serde_json::from_slice(&files[2].bytes).unwrap();
        assert_eq!(
            control.coordination_container.as_deref(),
            Some("control-coordination")
        );
        let authority: Target = serde_json::from_slice(&files[3].bytes).unwrap();
        assert_eq!(
            authority.coordination_container.as_deref(),
            Some("coordination")
        );
        let policy = backup_policy::read_writer_policy(&dir.path().join(POLICY)).unwrap();
        assert_eq!(policy.target, authority);
        assert!(!policy.retention_enabled && policy.disposable_writer.is_none());

        let target = archive_target::tests::linked(1);
        let (other_ops, other_op) = accepted("other-runtime", target, true, true);
        let other = bind(&other_ops, &other_op, &identity).unwrap();
        let other_files = other
            .generate(&operator, &self::validator(other.tenant()))
            .unwrap();
        assert!(
            other_files
                .iter()
                .all(|file| !names.contains(&file.secret_name))
        );
    }

    #[test]
    fn binding_refuses_missing_projection_wrong_identity_and_non_installer_launch() {
        let linked = archive_target::tests::linked(1);
        let identity = linked.writer_identities[0].clone();
        let mut wrong = identity.clone();
        wrong.client_id = "bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee".into();
        for (target, installer, declare, identity) in [
            (archive_target::tests::target(1), true, true, &identity),
            (linked.clone(), true, false, &identity),
            (linked.clone(), false, true, &identity),
            (linked, true, true, &wrong),
        ] {
            let (ops, op) = accepted("refuse-runtime", target, installer, declare);
            assert_eq!(
                bind(&ops, &op, identity).err().unwrap().code,
                "seed_runtime_config_unproven"
            );
        }
    }

    #[test]
    fn binding_refuses_when_the_authenticated_archive_generation_is_stale() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("stale-runtime", target, true, true);
        let writer = bind(&ops, &op, &identity).unwrap();
        let newer = format!("{}/archive-targets/{}/g2.json", ops.prefix, writer.tenant());
        assert!(ops.create(&newer, b"{}").unwrap());
        assert_eq!(
            bind(&ops, &op, &identity).err().unwrap().code,
            "archive_target_stale"
        );
    }

    #[test]
    fn rendering_refuses_rotation_collisions_nonpublic_fields_and_unusable_trust() {
        let target = archive_target::tests::linked(1);
        let identity = target.writer_identities[0].clone();
        let (ops, op) = accepted("refuse-trust", target, true, true);
        let writer = bind(&ops, &op, &identity).unwrap();
        let valid = validator(writer.tenant());
        let gateway = signer("gateway", 8);
        let bundle = public_bundle(&[&gateway], 1);
        let mut extra: Value = serde_json::from_slice(&bundle).unwrap();
        extra["keys"][0]["signing_key"] = json!("must not be copied");
        for invalid in [
            public_bundle(&[&gateway, &signer("gateway-previous", 7)], 1),
            public_bundle(&[&signer("gateway", 9)], 1),
            public_bundle(&[&signer(&ValidatorSigner::kid_for(writer.tenant()), 8)], 1),
            public_bundle(&[&gateway], 0),
            encode(&extra).unwrap(),
        ] {
            assert!(writer.generate(&trust(&invalid), &valid).is_err());
        }
        assert!(
            writer
                .generate(
                    &trust(&bundle),
                    &validator("0123456789abcdef0123456789abcdef")
                )
                .is_err()
        );
        for operator in [
            OperatorTrust {
                max_lifetime_ms: 59_999,
                ..trust(&bundle)
            },
            OperatorTrust {
                control_object: "authority.json",
                ..trust(&bundle)
            },
            OperatorTrust {
                poll_interval_ms: 5_000,
                ..trust(&bundle)
            },
        ] {
            assert!(writer.generate(&operator, &valid).is_err());
        }
    }
}
