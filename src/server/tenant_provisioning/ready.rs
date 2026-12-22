//! ITEM-010 production readiness (`vlite-server tenant-deployment ready`):
//! the CLI side of [`ready_create`] over the create's own bound stores.
//!
//! Every store it touches is the one the create's archive-target record
//! binds: the authority target file must name exactly the record's archive
//! (account, containers, prefix) and the gateway trust file's projection
//! store exactly its `control_projection`, for exactly the create's tenant.
//! The writer is read back read-only through an ARM client bound to this
//! operation (so a same-named app the operation did not create is
//! unknown), its `/ready` is fetched once at the FQDN its readback names,
//! and the authority head's manifest is resolved through the published HA
//! archive index. It publishes the operation's pending validation
//! admission and nothing else: never the route, guard or authority. Its
//! proof is causal (no clock proof is supplied), so activation is reported
//! refused (`serving_freshness_unproven`), never attempted.
use super::*;
use crate::server::{
    backup_policy,
    cloud_backup::{self, Sets},
    cloud_recovery, control_state,
    gateway_trust::GatewayTrustConfig,
};
use reader_inputs::Archive;
use serde_json::json;
use std::path::{Path, PathBuf};

/// The files `ready` reads its stores and trust from. The REST route takes
/// them only from the server's `--tenant-deployments-file`, never from a
/// request.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Files {
    #[serde(rename = "gateway_trust_file")]
    pub(super) trust: PathBuf,
    #[serde(rename = "authority_target_file")]
    pub(super) authority_target: PathBuf,
    #[serde(default, rename = "authority_shared_key_file")]
    pub(super) authority_key: Option<PathBuf>,
    /// The tenant's validator signer file ([`SignerFile`]). Without it the
    /// readiness proof is unauthenticated and activation is refused
    /// `validator_signer_unproven`.
    #[serde(default, rename = "validator_signer_file")]
    pub(super) validator_signer: Option<PathBuf>,
}

/// The REST readiness source. A disposable successor is observed against
/// its configured renewal grant, never a legacy installer receipt.
#[derive(Clone, Debug)]
pub(super) enum Config {
    Files(Files),
    Installed,
    Successor,
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match crate::server::unique_json::UniqueJson::deserialize(deserializer)?.0 {
            Value::String(mode) if mode == "installed" => Ok(Self::Installed),
            Value::String(mode) if mode == "successor" => Ok(Self::Successor),
            files @ Value::Object(_) => Files::deserialize(files)
                .map(Self::Files)
                .map_err(D::Error::custom),
            _ => Err(D::Error::custom(
                "ready must be \"installed\", \"successor\" or a ready files object",
            )),
        }
    }
}

/// A tenant-scoped validator signer under the admin directory: the public
/// bundle naming its key, the active key identity (`validator-<tenant>`),
/// its signing seed file and the envelope lifetime. The writer trusts it
/// only if the operator delivered that public key into the writer's bundle.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignerFile {
    public_key_bundle_file: PathBuf,
    active_kid: String,
    signing_key_file: PathBuf,
    lifetime_ms: u64,
}

const MAX_VALIDATOR_LIFETIME_MS: u64 = 300_000;

/// Loads the validator signer at `path`; any defect refuses
/// `validator_signer_invalid` without echoing key material.
pub(super) fn load_validator_signer(path: &Path) -> Result<ValidatorSigner, ApiError> {
    use crate::server::{gateway_trust, principal_envelope};
    let invalid = |why: String| refused("validator_signer_invalid", why);
    let file: SignerFile = serde_json::from_slice(
        &gateway_trust::read_bounded(path, gateway_trust::MAX_CONFIG_BYTES, "validator signer")
            .map_err(invalid)?,
    )
    .map_err(|_| invalid("the validator signer file is not a signer file".into()))?;
    if !(1..=MAX_VALIDATOR_LIFETIME_MS).contains(&file.lifetime_ms) {
        return Err(invalid(format!(
            "lifetime_ms must be 1..={MAX_VALIDATOR_LIFETIME_MS}"
        )));
    }
    let bundle = gateway_trust::read_bounded(
        &file.public_key_bundle_file,
        gateway_trust::MAX_CONFIG_BYTES,
        "validator public key bundle",
    )
    .map_err(invalid)?;
    let mut text = gateway_trust::read_bounded(&file.signing_key_file, 1024, "validator key")
        .map_err(invalid)?;
    let seed = std::str::from_utf8(&text)
        .map_err(|_| "invalid signing material")
        .and_then(principal_envelope::decode_seed);
    text.fill(0);
    let mut seed = seed.map_err(|why| invalid(why.into()))?;
    let signer = principal_envelope::Signer::from_gateway_bundle(
        principal_envelope::GatewayKeyBundle::new(&bundle, &file.active_kid, Some(&seed[..])),
    );
    seed.fill(0);
    Ok(ValidatorSigner {
        signer: signer.map_err(|why| invalid(why.into()))?,
        lifetime_ms: file.lifetime_ms,
        required: true,
    })
}

/// The request shape both surfaces accept: a 32-hex operation, a Container
/// App resource ID and a 12-character credential ID.
pub(super) fn request_valid(
    operation: &str,
    writer_app: &str,
    validator: &str,
) -> Result<(), &'static str> {
    if !is_hex(operation, 32) {
        return Err("the operation must be 32 lowercase hex");
    }
    if !matches!(
        resource_id::parse(writer_app),
        Some((resource_id::Type::ContainerApp, _))
    ) {
        return Err(
            "the writer app must be a Container App resource ID /subscriptions/<sub>/resourceGroups/<group>/providers/Microsoft.App/containerApps/<app>",
        );
    }
    if !validator_valid(validator) {
        return Err("the validator must be a 12-character credential ID");
    }
    Ok(())
}

pub(super) fn validator_valid(validator: &str) -> bool {
    validator.len() == 12
        && validator
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
}

/// One store's location as an archive-target record binds it.
type Location<'a> = (&'a str, &'a str, Option<&'a str>, &'a str);

fn refused(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message.into())
}

/// The bound create's stores, checked before any of them is contacted.
struct Bound {
    archive: Archive,
    audience: String,
    projection: control_state::Source,
    s_ctl_ms: u64,
}

/// Loads `operation`, requires a create with a bound archive target and a
/// projection trust file for its tenant whose store is the bound
/// projection. Reads only local files and the operation store.
fn bind(ops: &Operations, operation: &str, trust: &Path) -> Result<(Loaded, Bound), ApiError> {
    let loaded = ops.load(operation)?;
    if loaded.intent.kind() != Kind::Create {
        return Err(invalid("only a create operation proves readiness"));
    }
    let archive = archive_target::bound(ops, &loaded.intent)?;
    let trust =
        GatewayTrustConfig::read(trust).map_err(|error| refused("ready_trust_invalid", error))?;
    let (audience, store, tenant, s_ctl_ms) = trust.projection().ok_or_else(|| {
        refused(
            "ready_trust_unbound",
            "the gateway trust file must decide from the tenant's control projection",
        )
    })?;
    if tenant != loaded.intent.tenant_id {
        return Err(refused(
            "ready_trust_unbound",
            "the gateway trust file projects another tenant",
        ));
    }
    if archive.control_projection.is_none() {
        return Err(refused(
            "ready_projection_unbound",
            "the create's archive target binds no control projection",
        ));
    }
    let bound = Bound {
        audience: audience.to_owned(),
        projection: store.clone(),
        s_ctl_ms,
        archive,
    };
    Ok((loaded, bound))
}

/// Connects `target` only if it names exactly `at`, and only if the file
/// read before and after connecting is the same bytes.
fn connect_at(target: &Path, key: Option<&Path>, at: Location<'_>) -> Result<Sets, ApiError> {
    let unbound = || {
        refused(
            "ready_target_unbound",
            "a target file does not name the store the create's archive target binds",
        )
    };
    let bytes = backup_policy::read_limited(target)
        .ok()
        .flatten()
        .ok_or_else(unbound)?;
    let parsed: cloud_backup::Target = serde_json::from_slice(&bytes).map_err(|_| unbound())?;
    parsed.validate().map_err(|_| unbound())?;
    let found = (
        parsed.account.as_str(),
        parsed.container.as_str(),
        parsed.coordination_container.as_deref(),
        parsed.prefix.as_str(),
    );
    if found != at {
        return Err(unbound());
    }
    let sets = cloud_recovery::connect_explicit(target, key).map_err(|error| {
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.code, error.message)
    })?;
    if backup_policy::read_limited(target).ok().flatten().as_ref() != Some(&bytes) {
        return Err(unbound());
    }
    Ok(sets)
}

/// The production readiness of `operation`'s writer `writer_app`, for the
/// validator credential `validator`; `control` is the shared control state
/// the projection is published from and `client_id` the ARM identity.
#[allow(clippy::too_many_arguments)]
pub(super) fn ready(
    ops: &Operations,
    control: &control_state::Source,
    operation: &str,
    writer_app: &str,
    validator: &str,
    files: &Files,
    client_id: Option<String>,
    handoff: Option<&seed::Handoff>,
    custody: Option<&seed::custody::Directory>,
) -> Result<Value, ApiError> {
    let (loaded, bound) = bind(ops, operation, &files.trust)?;
    // Without a configured handoff only an unencrypted create can be ready:
    // `ready_create` refuses an encrypted one lacking key provenance.
    let provenance = handoff
        .map(|handoff| seed::custody::delivery::provenance(ops, handoff, operation, writer_app))
        .transpose()?
        .flatten();
    if provenance.as_ref().and_then(|p| p.completion()).is_some() {
        use seed::custody::runtime;
        if bound.audience != runtime::audience(&loaded.intent.tenant_id)
            || bound.projection.object != runtime::CONTROL_OBJECT
            || bound.s_ctl_ms != runtime::S_CTL_MS
        {
            return Err(refused(
                "ready_trust_unbound",
                "the readiness publisher must match the installed writer's projection",
            ));
        }
    }
    // An explicit signer file wins; else the tenant's automatic signer from
    // the private admin custody; else the proof stays unauthenticated.
    let (validation, validator_key) = match (&files.validator_signer, custody) {
        (Some(path), _) => (Some(load_validator_signer(path)?), Value::Null),
        (None, Some(custody)) => {
            let automatic = custody.validator(ops, &loaded.intent.tenant_id)?;
            (Some(automatic.signer), automatic.public)
        }
        (None, None) => (None, Value::Null),
    };
    let intent = &loaded.intent;
    let archive = &bound.archive;
    let projection_at = archive
        .control_projection
        .as_ref()
        .expect("bind requires a bound projection");
    // Both target files are checked before either store is contacted.
    let check = |path: &Path, at: Location<'_>| -> Result<(), ApiError> {
        let bytes = backup_policy::read_limited(path).ok().flatten();
        let parsed = bytes
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<cloud_backup::Target>(bytes).ok());
        match parsed {
            Some(t)
                if (
                    t.account.as_str(),
                    t.container.as_str(),
                    t.coordination_container.as_deref(),
                    t.prefix.as_str(),
                ) == at =>
            {
                Ok(())
            }
            _ => Err(refused(
                "ready_target_unbound",
                "a target file does not name the store the create's archive target binds",
            )),
        }
    };
    let archive_at: Location<'_> = (
        &archive.account,
        &archive.container,
        archive.coordination_container.as_deref(),
        &archive.prefix,
    );
    let projection_location: Location<'_> = (
        &projection_at.account,
        &projection_at.container,
        projection_at.coordination_container.as_deref(),
        &projection_at.prefix,
    );
    check(&files.authority_target, archive_at)?;
    check(&bound.projection.target_file, projection_location)?;
    let authority_sets = connect_at(
        &files.authority_target,
        files.authority_key.as_deref(),
        archive_at,
    )?;
    let projection_sets = connect_at(
        &bound.projection.target_file,
        bound.projection.shared_key_file.as_deref(),
        projection_location,
    )?;
    let source = control.connect().map_err(|error| {
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.code, error.message)
    })?;
    let mut report = ready_over(
        ops,
        intent,
        source,
        &authority_sets,
        &projection_sets,
        (&bound.audience, &bound.projection.object, bound.s_ctl_ms),
        (writer_app, validator),
        client_id,
        validation.as_ref(),
        provenance.as_ref(),
    )?;
    report["validator_key"] = validator_key;
    Ok(report)
}

/// `ready` under `"ready":"installed"`: the stores, audience, object and
/// S_ctl of exactly the projection `operation`'s generated encrypted
/// installer was delivered, rebound from its authenticated retained launch
/// ([`seed::custody::delivery::ready_binding`]) and reached as the
/// controller's `client_id` through `connect`, archive first. Verify the
/// original delivery and signer before opening either tenant store.
pub(super) fn installed(
    deployments: &Deployments,
    operation: &str,
    writer_app: &str,
    validator: &str,
    client_id: Option<String>,
    connect: impl Fn(&cloud_backup::Target) -> Result<Sets, ApiError>,
) -> Result<Value, ApiError> {
    use seed::custody::runtime;
    let ops = deployments.ops();
    let binding = seed::custody::delivery::ready_binding(
        deployments,
        operation,
        writer_app,
        validator,
        client_id,
    )?;
    let intent = &binding.loaded.intent;
    let automatic = deployments
        .custody()?
        .recorded_validator(ops, &intent.tenant_id)?;
    let open = |target| {
        binding
            .provenance
            .check_ready_claim(ops, &deployments.objects().read()?.0, intent)?;
        connect(target)
    };
    let authority_sets = open(&binding.archive)?;
    let projection_sets = open(&binding.control)?;
    let audience = runtime::audience(&intent.tenant_id);
    let mut report = ready_over(
        ops,
        intent,
        deployments.objects().clone(),
        &authority_sets,
        &projection_sets,
        (&audience, runtime::CONTROL_OBJECT, runtime::S_CTL_MS),
        (writer_app, validator),
        binding.archive.client_id.clone(),
        Some(&automatic.signer),
        Some(&binding.provenance),
    )?;
    report["validator_key"] = automatic.public;
    Ok(report)
}

/// The common tail of both readiness sources: publish from `source` to
/// the projection's `object` under `audience` and `s_ctl_ms`, read the
/// authority from the archive, the writer through an ARM client bound to
/// this operation as `client_id`, and prove readiness ([`ready_create`]).
#[allow(clippy::too_many_arguments)]
fn ready_over(
    ops: &Operations,
    intent: &Intent,
    source: control_state::Objects,
    authority_sets: &Sets,
    projection_sets: &Sets,
    (audience, object, s_ctl_ms): (&str, &str, u64),
    (writer_app, validator): (&str, &str),
    client_id: Option<String>,
    validation: Option<&ValidatorSigner>,
    provenance: Option<&seed::custody::delivery::KeyProvenance>,
) -> Result<Value, ApiError> {
    let (store, prefix) = projection_sets.coordination();
    let publisher =
        projection::Publisher::new(source, store, format!("{prefix}{object}"), s_ctl_ms)
            .map_err(|message| refused("ready_trust_invalid", message))?;
    let (store, prefix) = authority_sets.coordination();
    let authority = AuthorityStore::new(store, prefix);
    let client = arm::ArmClient::new(
        BTreeMap::new(),
        crate::server::cloud_backup::azure::IdentitySource::from_env(),
        client_id,
    )?
    .with_bound_creates(&intent.operation_id)?;
    let installed = provenance.filter(|p| p.installed_readiness());
    let owner = format!("{}:{}", aca::OWNER_TAG, intent.tenant_id);
    let https = installed
        .map(|_| aca::evidence::https::builder().build())
        .transpose()
        .map_err(|_| proof_refused())?;
    let (proof, route) = ready_create(
        ops,
        &authority,
        intent,
        &publisher,
        audience,
        validator,
        crate::server::serve_mode::unix_ms,
        writer_app,
        |id| match installed {
            Some(p) => client
                .installed_writer(id, &owner, p.body())
                .filter(|app| p.observed(app))
                .map(Some)
                .ok_or_else(|| "installed_origin_unproven".into()),
            None => client.app_readback(id),
        },
        |url| match &https {
            Some(http) => Served::ready_get_with(http, url),
            None => Served::ready_get(url),
        },
        |id, fqdn| {
            client
                .read_against(id, provenance.map(|p| (p, fqdn)))
                .map_err(|_| aca::unknown())
        },
        |record| {
            if provenance.and_then(|p| p.completion()).is_some() {
                return authority_sets.installed_manifest(record);
            }
            let head = record.head.as_ref().ok_or_else(proof_refused)?;
            Ok(authority_sets
                .open_archive_ha_at(head)?
                .head
                .manifest_sha256)
        },
        None,
        validation,
        |url, token| match &https {
            Some(http) => aca::evidence::https::writer_listing(http, url, token).map(|r| r.0),
            None => Served::authenticated_get(url, token),
        },
        provenance,
        |url, token| match &https {
            Some(http) => aca::evidence::https::writer_listing(http, url, token),
            None => Served::listing_get(url, token),
        },
    )?;
    Ok(report(&proof, &route))
}

/// The proof, its route and the activation decision: a causal proof is
/// refused for freshness first, then an unauthenticated one.
pub(super) fn report(proof: &Proof, route: &Route) -> Value {
    let refusal = if !proof.clocked {
        Some(serving_freshness_unproven())
    } else if !proof.authenticated {
        Some(validator_signer_unproven())
    } else {
        None
    };
    json!({
        "operation_id": proof.operation_id,
        "proof": {
            "digest": proof.digest,
            "route_digest": proof.route_digest,
            "epoch": proof.epoch,
            "lineage": format!("{:016x}", proof.lineage),
            "freshness": if proof.clocked { "clock" } else { "causal" },
            "validation": if proof.authenticated { "authenticated" } else { "unauthenticated" },
        },
        "route": route,
        "activation": match refusal {
            Some(error) => json!({"state": "refused", "code": error.code, "message": error.message}),
            None => json!({"state": "eligible"}),
        },
    })
}

#[cfg(test)]
mod tests;
