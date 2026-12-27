//! Logical reservations for generated installers sharing an operation store.
//! Neither the ARM mapping nor the declared share proves physical exclusion.
use super::*;

fn refused() -> ApiError {
    conflict(
        "writer_storage_conflict",
        "the writer's storage mapping and Azure Files share must both be reserved exclusively for this create",
    )
}

pub(in super::super) fn valid_share(account: &str, share: &str) -> bool {
    let valid = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    (3..=24).contains(&account.len())
        && account.bytes().all(valid)
        && (3..=63).contains(&share.len())
        && share.bytes().all(|b| valid(b) || b == b'-')
        && !share.starts_with('-')
        && !share.ends_with('-')
        && !share.contains("--")
}

/// Only the two exact storage declarations emitted by the profile generator.
pub(in super::super) fn file_share(body: &Value) -> Option<(&str, &str)> {
    let properties = &body["properties"];
    let (account, share) = if let Some(nfs) = properties.get("nfsAzureFile") {
        let server = nfs["server"].as_str()?;
        let account = server.strip_suffix(".file.core.windows.net")?;
        let path = nfs["shareName"].as_str()?;
        let share = path.strip_prefix(&format!("/{account}/"))?;
        if *body
            != json!({"properties":{"nfsAzureFile":{
                "server":server, "shareName":path, "accessMode":"ReadWrite"
            }}})
        {
            return None;
        }
        (account, share)
    } else {
        let smb = &properties["azureFile"];
        let account = smb["accountName"].as_str()?;
        let share = smb["shareName"].as_str()?;
        if *body
            != json!({"properties":{"azureFile":{
                "accountName":account, "shareName":share, "accessMode":"ReadWrite"
            }}})
        {
            return None;
        }
        (account, share)
    };
    valid_share(account, share).then_some((account, share))
}

pub(in super::super) fn bindings(profile: &aca::Profile) -> Result<[String; 2], ApiError> {
    let dest = configured_destination(profile).map_err(|_| refused())?;
    let app = aca::without_seed_install_volume(&profile.bodies()[&dest.writer]);
    if !app["properties"]["template"]["volumes"]
        .as_array()
        .is_some_and(|volumes| volumes.len() == 1)
    {
        return Err(refused());
    }
    if !profile
        .resources()
        .iter()
        .any(|r| r.resource == dest.storage && r.ownership == aca::Ownership::Verified)
    {
        return Err(refused());
    }
    let (account, share) = file_share(&profile.bodies()[&dest.storage]).ok_or_else(refused)?;
    let share = sha256_hex(format!("{account}/{share}").as_bytes());
    let child = sha256_hex(dest.storage.to_ascii_lowercase().as_bytes());
    Ok([
        format!("shares/{share}.json"),
        format!("mappings/{child}.json"),
    ])
}

fn names(ops: &Operations, profile: &aca::Profile) -> Result<[String; 2], ApiError> {
    Ok(bindings(profile)?.map(|binding| format!("{}/writer-storage/{binding}", ops.prefix)))
}

/// Reject known conflicts before retaining a new request. The create-only
/// writes below, not this early read, decide competing submissions.
pub(in super::super) fn available(
    ops: &Operations,
    profile: &aca::Profile,
    operation: &str,
) -> Result<(), ApiError> {
    if profile.installer_body(operation).is_some() {
        for name in names(ops, profile).map_err(|_| {
            invalid(
                "the installer requires a single verified writable Azure Files mapping and share",
            )
        })? {
            if ops.get(&name)?.is_some() {
                return Err(refused());
            }
        }
    }
    Ok(())
}

const RECEIPT: &str = "writer-storage.json";

/// Bind only after the immutable intent and original key are durable. A
/// partial claim stays reserved; only the same create may finish the pair.
/// Once receipted, even a replay before the first seed must only verify.
pub(in super::super) fn bind(
    ops: &Operations,
    profile: &aca::Profile,
    intent: &Intent,
) -> Result<(), ApiError> {
    if profile.installer_body(&intent.operation_id).is_none() {
        return Ok(());
    }
    let receipt = ops.name(&intent.operation_id, RECEIPT);
    if ops.get(&receipt)?.is_some() || ops.read_journal(&intent.operation_id)?.1.is_some() {
        return verify(ops, profile, intent);
    }
    if let Payload::Create {
        archive_target: Some(target),
        ..
    } = &intent.payload
    {
        archive_target::check_static(ops, target, Some(intent))?;
    }
    let expected = owner(intent);
    let claims = names(ops, profile)?;
    for name in &claims {
        if ops.get(name)?.is_some_and(|(bytes, _)| bytes != expected) {
            return Err(refused());
        }
    }
    for name in claims.into_iter().chain([receipt]) {
        if !ops.create(&name, &expected)?
            && ops.get(&name)?.ok_or_else(indeterminate)?.0 != expected
        {
            return Err(refused());
        }
    }
    verify(ops, profile, intent)
}

fn owner(intent: &Intent) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": "vlite.writer-storage/1",
        "operation_id": intent.operation_id,
        "request_digest": intent.request_digest,
        "tenant_id": intent.tenant_id,
    }))
    .expect("serializing string fields cannot fail")
}

pub(in super::super) fn verify(
    ops: &Operations,
    profile: &aca::Profile,
    intent: &Intent,
) -> Result<(), ApiError> {
    if profile.installer_body(&intent.operation_id).is_some() {
        let expected = owner(intent);
        let receipt = ops.name(&intent.operation_id, RECEIPT);
        for name in names(ops, profile)?.into_iter().chain([receipt]) {
            if ops.get(&name)?.ok_or_else(refused)?.0 != expected {
                return Err(refused());
            }
        }
    }
    Ok(())
}
