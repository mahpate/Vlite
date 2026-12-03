//! Offline seed CLI admission; no authority connection changes.
use super::*;
use crate::server::{backup_policy, cloud_backup::Target, tenant_provisioning};
use std::collections::BTreeMap;

const INCONSISTENT: &str = "invalid_target: the authority target could not be read consistently";

fn bind_target(
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    retained: &Target,
) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    let before = before
        .filter(|bytes| bytes.len() <= 65_536)
        .ok_or(INCONSISTENT)?;
    if Some(before) != after {
        return Err(INCONSISTENT.into());
    }
    let parsed: Target = serde_json::from_slice(before).map_err(|_| INCONSISTENT)?;
    if &parsed != retained {
        return Err(INCONSISTENT.into());
    }
    Ok(Sha256::digest(before).into())
}

fn approval(
    values: &mut BTreeMap<&'static str, OsString>,
) -> Result<Option<tenant_provisioning::AbsentSeedApproval>, String> {
    match (
        values.remove("--tenant-id"),
        values.remove("--approve-no-readers"),
    ) {
        (None, None) => Ok(None),
        (Some(tenant), Some(version)) => {
            let tenant = tenant
                .into_string()
                .map_err(|_| "invalid_arguments: invalid seed approval")?;
            let version = version
                .into_string()
                .map_err(|_| "invalid_arguments: invalid seed approval")?;
            tenant_provisioning::AbsentSeedApproval::new(tenant, &version)
                .map(Some)
                .map_err(|_| "invalid_arguments: invalid seed approval".into())
        }
        _ => Err(
            "invalid_arguments: --tenant-id and --approve-no-readers are required together".into(),
        ),
    }
}

pub(super) fn command(
    mut values: BTreeMap<&'static str, OsString>,
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
) -> Result<Value, String> {
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {AUTHORITY_USAGE}");
    let api = |error: ApiError| format!("{}: {}", error.code, error.message);
    let approval = approval(&mut values)?;
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(&format!("{name} is required")))
    };
    let target = PathBuf::from(required("--target-file")?);
    let installation = utf8("--installation-id", required("--installation-id")?)?;
    let scope = utf8("--scope-id", required("--scope-id")?)?;
    let policy = PathBuf::from(required("--archive-policy-file")?);
    let staging = PathBuf::from(required("--staging-dir")?);
    let seed_id = required("--seed-id")?
        .into_string()
        .ok()
        .filter(|id| tenant_provisioning::is_hex(id, 32))
        .ok_or_else(|| usage("--seed-id must be 32 lowercase hexadecimal characters"))?;
    let dimensions = required("--dimensions")?
        .into_string()
        .ok()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .ok_or_else(|| usage("--dimensions must be a decimal integer"))?
        .parse::<usize>()
        .unwrap_or(usize::MAX);
    let publication = tenant_provisioning::SeedPublication::new(
        installation,
        scope,
        staging,
        seed_id,
        dimensions,
    )
    .map_err(api)?;
    let key = values.remove("--shared-key-file").map(PathBuf::from);
    let before = if approval.is_some() {
        Some(
            backup_policy::read_limited(&target)
                .map_err(|_| INCONSISTENT)?
                .ok_or(INCONSISTENT)?,
        )
    } else {
        None
    };
    let authority = connect(&target, key.as_deref())?;
    if let Some(before) = &before {
        let after = backup_policy::read_limited(&target).map_err(|_| INCONSISTENT)?;
        bind_target(Some(before), after.as_deref(), &authority.target)?;
    }
    let policy = backup_policy::read_writer_policy(&policy).map_err(|e| e.to_string())?;
    backup_policy::check_writer_target(&policy.target, &authority.target).map_err(api)?;
    if policy.disposable_writer.is_none() {
        return Err("invalid_arguments: archive_policy_invalid: seed publication needs a disposable writer policy (disposable_writer.max_unarchived_commits and max_unarchived_bytes)".into());
    }
    let capture = backup_policy::Admitted {
        policy,
        revision: Some(crate::server::admin::now_ms() as u64),
    }
    .capture()
    .map_err(api)?;
    match (approval, before) {
        (Some(approval), Some(bytes)) => publication.publish_approved(
            &authority.store,
            &authority.sets,
            &Guards::of(&authority.store),
            &capture,
            &approval,
            &bytes,
        ),
        (None, None) => publication.publish(
            &authority.store,
            &authority.sets,
            &Guards::of(&authority.store),
            &capture,
        ),
        _ => return Err(INCONSISTENT.into()),
    }
    .map_err(api)
}

#[cfg(test)]
#[path = "seed_publication_tests.rs"]
mod tests;
