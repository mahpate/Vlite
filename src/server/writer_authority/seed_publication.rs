//! `authority seed-publish` (DD-009 S5 23(c); WP-B1, decision 32(b)): the
//! offline seed publication's CLI admission. Every input is validated, and
//! the archive policy admitted against the connected target, before the
//! facade seeds or writes anything. The lineage and the writer ID are the
//! protocol's outputs, so neither is an input, and the seed is never
//! encrypted. The explicit pair `--tenant-id <32 lowercase hex>
//! --approve-no-readers absent-v1` (both or neither, with no default)
//! also captures an immutable ABSENT seed origin, bound to the exact bytes
//! of the target file the connection read (Amendment 1). `connect` itself
//! is unchanged.
use super::*;
use crate::server::{backup_policy, cloud_backup::Target, tenant_provisioning};
use std::collections::BTreeMap;

/// `connect`'s own refusal of a target it cannot read consistently, which
/// is an approved publication's only target refusal (Amendment 1).
const INCONSISTENT: &str = "invalid_target: the authority target could not be read consistently";
/// The only approval version: an immutable ABSENT origin (no readers).
const ABSENT_V1: &str = "absent-v1";
/// The bound `backup_policy::read_limited` reads a target file within.
const TARGET_MAX: usize = 64 * 1024;

/// Amendment 1, steps 1 to 5: the target file's bytes read before
/// (`before`) and after (`after`) the connection are the same, and they
/// parse to the target the connection `retained`. Returns their SHA-256,
/// the approved origin's `archive_target_sha256`.
fn bind_target(
    before: Option<&[u8]>,
    after: Option<&[u8]>,
    retained: &Target,
) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    let before = before
        .filter(|bytes| bytes.len() <= TARGET_MAX)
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

/// The approval pair, checked before any other argument: both flags or
/// neither. A refusal names the flag and the form it needs, with the usage,
/// never the value given. The facade's validating constructor stays the
/// only way to an approval.
fn approval(
    values: &mut BTreeMap<&'static str, OsString>,
) -> Result<Option<tenant_provisioning::AbsentSeedApproval>, String> {
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {AUTHORITY_USAGE}");
    match (
        values.remove("--tenant-id"),
        values.remove("--approve-no-readers"),
    ) {
        (None, None) => Ok(None),
        (Some(tenant), Some(version)) => {
            let tenant = tenant
                .into_string()
                .ok()
                .filter(|id| tenant_provisioning::is_hex(id, 32))
                .ok_or_else(|| usage("--tenant-id must be 32 lowercase hexadecimal characters"))?;
            if version.to_str() != Some(ABSENT_V1) {
                return Err(usage("--approve-no-readers must be absent-v1"));
            }
            tenant_provisioning::AbsentSeedApproval::new(tenant, ABSENT_V1)
                .map(Some)
                .map_err(|_| usage("the seed approval is invalid"))
        }
        _ => Err(usage(
            "--tenant-id and --approve-no-readers are required together",
        )),
    }
}

/// `authority seed-publish`: prints the facade's receipt, `/1` without the
/// approval pair and `/2` with it. Nothing serves or listens.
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
    // S7a finding 1 (coordinator ruling): the seed's installation ID must be
    // one its disposable writers' archive runtime can seed. Refused before
    // the target is read, the approval written or anything seeded.
    if !backup_policy::valid_installation(&installation) {
        return Err(usage(backup_policy::INVALID_INSTALLATION));
    }
    let scope = utf8("--scope-id", required("--scope-id")?)?;
    let policy = PathBuf::from(required("--archive-policy-file")?);
    let staging = PathBuf::from(required("--staging-dir")?);
    let seed_id = required("--seed-id")?
        .into_string()
        .ok()
        .filter(|id| tenant_provisioning::is_hex(id, 32))
        .ok_or_else(|| usage("--seed-id must be 32 lowercase hexadecimal characters"))?;
    // Any run of digits parses; one too large for usize is refused below as
    // unsupported dimensions, like any other count out of range.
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
    // Amendment 1: an approved publication keeps the exact target-file bytes
    // it reads before the connection, with its approval.
    let approved = approval
        .map(|approval| match backup_policy::read_limited(&target) {
            Ok(Some(before)) => Ok((approval, before)),
            _ => Err(INCONSISTENT.to_owned()),
        })
        .transpose()?;
    let authority = connect(&target, key.as_deref()).map_err(|error| {
        // Review 28357fb0 F2: every target refusal of an approved
        // publication is the consistency refusal; credential and store
        // refusals keep their own.
        if approved.is_some() && error.starts_with("invalid_target:") {
            INCONSISTENT.to_owned()
        } else {
            error
        }
    })?;
    if let Some((_, before)) = &approved {
        let after = backup_policy::read_limited(&target).map_err(|_| INCONSISTENT)?;
        bind_target(Some(before), after.as_deref(), &authority.target)?;
    }
    // Admitted as a disposable writer's start admits it (CR-S3-1), and
    // captured as its runtime captures it, with this admission as the
    // revision.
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
    let guards = Guards::of(&authority.store);
    match &approved {
        Some((approval, bytes)) => publication.publish_approved(
            &authority.store,
            &authority.sets,
            &guards,
            &capture,
            approval,
            bytes,
        ),
        None => publication.publish(&authority.store, &authority.sets, &guards, &capture),
    }
    .map_err(api)
}

#[cfg(test)]
#[path = "seed_publication_tests.rs"]
mod tests;
