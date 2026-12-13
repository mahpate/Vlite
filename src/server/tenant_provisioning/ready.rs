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
    if validator.len() != 12
        || !validator
            .bytes()
            .all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b))
    {
        return Err("the validator must be a 12-character credential ID");
    }
    Ok(())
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
pub(super) fn ready(
    ops: &Operations,
    control: &control_state::Source,
    operation: &str,
    writer_app: &str,
    validator: &str,
    files: &Files,
    client_id: Option<String>,
) -> Result<Value, ApiError> {
    let (loaded, bound) = bind(ops, operation, &files.trust)?;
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
    let (store, prefix) = projection_sets.coordination();
    let source = control.connect().map_err(|error| {
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, error.code, error.message)
    })?;
    let publisher = projection::Publisher::new(
        source,
        store,
        format!("{prefix}{}", bound.projection.object),
        bound.s_ctl_ms,
    )
    .map_err(|message| refused("ready_trust_invalid", message))?;
    let (store, prefix) = authority_sets.coordination();
    let authority = AuthorityStore::new(store, prefix);
    let client = arm::ArmClient::new(
        BTreeMap::new(),
        crate::server::cloud_backup::azure::IdentitySource::from_env(),
        client_id,
    )?
    .with_bound_creates(&intent.operation_id)?;
    let (proof, route) = ready_create(
        ops,
        &authority,
        intent,
        &publisher,
        &bound.audience,
        validator,
        crate::server::serve_mode::unix_ms,
        writer_app,
        |id| client.app_readback(id),
        Served::ready_get,
        |id| aca::Arm::read(&client, id).map_err(|_| aca::unknown()),
        |head| {
            Ok(authority_sets
                .open_archive_ha_at(head)?
                .head
                .manifest_sha256)
        },
        None,
    )?;
    Ok(report(&proof, &route))
}

/// The proof, its route and the activation decision a causal proof gets.
fn report(proof: &Proof, route: &Route) -> Value {
    let refusal = (!proof.clocked).then(serving_freshness_unproven);
    json!({
        "operation_id": proof.operation_id,
        "proof": {
            "digest": proof.digest,
            "route_digest": proof.route_digest,
            "epoch": proof.epoch,
            "lineage": format!("{:016x}", proof.lineage),
            "freshness": if proof.clocked { "clock" } else { "causal" },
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
