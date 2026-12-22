//! DD-009 S5: offline, one-shot disposable seed publication.
#![cfg_attr(not(test), allow(dead_code))]

use super::*;
use crate::maintenance;
use crate::server::{
    admin,
    authority::{AuthorityError, AuthorityStore, Claim, HeadRef, Observed, Phase, WriterProfile},
    cloud_backup::{self as cloud, HaManifest, PolicyCapture, Sets, Upload},
    recovery_bundle,
    tenant_provisioning::guard::Guards,
    webhooks,
};

pub(in crate::server) struct Publish<'a> {
    pub authority: &'a AuthorityStore,
    pub sets: &'a Sets,
    pub guards: &'a Guards,
    pub policy: &'a PolicyCapture,
    pub installation: &'a str,
    pub scope: &'a str,
    pub staging: &'a Path,
    pub seed_id: &'a str,
    pub config: &'a SeedConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct PublishReceipt {
    pub schema: String,
    pub seed_receipt_digest: String,
    pub writer_id: String,
    pub epoch: u64,
    pub head: HeadRef,
}

fn claimed() -> ApiError {
    conflict(
        "seed_publish_claimed",
        "the seed authority is already claimed; only a transfer can clear the claim",
    )
}

fn base_present() -> ApiError {
    conflict(
        "seed_publish_base_present",
        "seed publication requires an authority without a recovery base or an existing head",
    )
}

fn mismatch() -> ApiError {
    conflict(
        "seed_publish_receipt_mismatch",
        "the published head or receipt does not describe this seed publication; artifacts are preserved",
    )
}

fn identity(input: &Publish<'_>, observed: &Observed, lineage: &str) -> Result<(), ApiError> {
    let record = &observed.record;
    if record.installation_id != input.installation
        || record.scope_id != input.scope
        || record.lineage != lineage
        || record.writer_profile != Some(WriterProfile::DisposableV1)
    {
        return Err(conflict(
            "authority_identity_mismatch",
            "the authority identity, seed lineage or writer profile differs",
        ));
    }
    Ok(())
}

/// No control-state, guard, routing, listener or lifecycle-journal writes.
/// The caller supplies already-built stores and the admitted policy capture.
pub(in crate::server) fn seed_publish(input: &Publish<'_>) -> Result<PublishReceipt, ApiError> {
    if input.config.encrypted() {
        return Err(unsupported("encrypted seed publication is not supported"));
    }
    preflight(input)?;
    let seed = seed(input.staging, input.seed_id, input.config, None)?;
    publish_seed(input, &seed, true)
}

fn preflight(input: &Publish<'_>) -> Result<(), ApiError> {
    input.policy.check().map_err(internal)?;
    super::no_readers_authorization::legacy_preflight(input)
        .map_err(super::no_readers_authorization::api)
}

fn owner_version(input: &Publish<'_>) -> Result<Option<String>, ApiError> {
    let (store, prefix) = input.sets.coordination();
    match Sets::read_owner(&*store, &prefix)? {
        None => Ok(None),
        Some((owner, etag)) if owner == input.installation && !etag.trim().is_empty() => {
            Ok(Some(etag))
        }
        Some(_) => Err(mismatch()),
    }
}

/// Keyless publication keeps the writer-claim check: only a held guard
/// refuses. DD-009 decision 23(a): `enable_writes` opens the next epoch to
/// the lifecycle operation's own successor, not to a standalone encrypted
/// seed, so an encrypted seed also refuses a write-enabled guard. One read
/// per check; released or absent admits, unreadable or invalid refuses.
fn check_guard(input: &Publish<'_>, encrypted: bool) -> Result<(), ApiError> {
    use super::super::guard::{Refusal, State};
    let refusal = if encrypted {
        match input.guards.current()?.map(|guard| guard.state) {
            Some(State::Held) => Refusal::WriteDisabled,
            Some(State::WriteEnabled) => Refusal::Reserved,
            Some(State::Released) | None => return Ok(()),
        }
    } else {
        match input.guards.check_write_enable() {
            Ok(()) => return Ok(()),
            Err(refusal) => refusal,
        }
    };
    let status = match refusal {
        Refusal::Reserved | Refusal::WriteDisabled => StatusCode::CONFLICT,
        Refusal::Unavailable | Refusal::Invalid => StatusCode::SERVICE_UNAVAILABLE,
    };
    Err(ApiError::new(status, refusal.code(), refusal.message()))
}

/// Offline only: no seed creation, key generation or no-readers approval.
/// The receipt comes from the original handoff, not from the staging directory.
pub(in super::super) fn publish_encrypted(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    source: &dyn SeedKeySource,
) -> Result<PublishReceipt, ApiError> {
    if !input.config.encrypted() {
        return Err(unsupported("the staged seed must be encrypted"));
    }
    let (store, prefix) = input.sets.coordination();
    if prefix != input.authority.prefix() || !Arc::ptr_eq(&store, &input.authority.objects()) {
        return Err(mismatch());
    }
    let input = &Publish {
        guards: &Guards::of(input.authority),
        ..*input
    };
    preflight(input)?;
    check_guard(input, true)?;
    let owner = owner_version(input)?;
    let key = resolve_key(input.config, source)?.ok_or_else(unverified)?;
    let (retained, bytes) = verified(
        input.staging,
        input.seed_id,
        input.config,
        Some(&key),
        Some((MAX_BYTES, unverified)),
    )?;
    if &retained != seed {
        return Err(unverified());
    }
    if owner_version(input)? != owner {
        return Err(mismatch());
    }
    publish(input, seed, true, Some((&key, bytes)))
}

pub(super) fn publish_seed(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    legacy: bool,
) -> Result<PublishReceipt, ApiError> {
    publish(input, seed, legacy, None)
}

fn publish(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    local_receipt: bool,
    encrypted: Option<(&EncryptionKey, Vec<u8>)>,
) -> Result<PublishReceipt, ApiError> {
    let key = check_key(input.config, encrypted.as_ref().map(|(key, _)| *key))?;
    let receipt_digest = seed_digest(input, seed)?;
    let lineage = cloud::lineage_hex(seed.lineage);
    let observed = match input.authority.read() {
        Ok(observed) => observed,
        Err(AuthorityError::Missing) => {
            if key.is_some() {
                // A lost authority is not permission to start the lineage over.
                if present(&publication_path(input))? {
                    return Err(mismatch());
                }
                super::no_readers_authorization::pristine_history(input)
                    .map_err(super::no_readers_authorization::api)?;
                preflight(input)?;
                check_guard(input, true)?;
            }
            match input.authority.create_profiled(
                input.installation,
                input.scope,
                &lineage,
                Some(WriterProfile::DisposableV1),
            ) {
                Ok(observed) => observed,
                Err(AuthorityError::Exists) => input.authority.read()?,
                Err(error) => return Err(error.into()),
            }
        }
        Err(error) => return Err(error.into()),
    };
    identity(input, &observed, &lineage)?;
    let record = &observed.record;
    if record.phase == Phase::Serving && record.head.is_some() && record.base.is_none() {
        let owner = owner_version(input)?.ok_or_else(mismatch)?;
        return recover(
            input,
            seed,
            &observed,
            local_receipt,
            key,
            receipt_digest,
            owner,
        );
    }
    // Seed review B1: a recovery base means a transfer froze a head, so a
    // writer claimed over it is that transfer's successor, not a seed
    // publication that stopped before its head. The base takes precedence.
    if record.base.is_some() {
        return Err(base_present());
    }
    if record.writer_id.is_some() {
        return Err(claimed());
    }
    if record.head.is_some() {
        return Err(base_present());
    }
    if record.phase != Phase::Recovering {
        return Err(mismatch());
    }
    if key.is_some() {
        if present(&publication_path(input))? {
            return Err(mismatch());
        }
        preflight(input)?;
    }
    check_guard(input, key.is_some())?;
    let now = admin::now_ms() as u64;
    let (claim, claimed) = input
        .authority
        .claim(&observed, now)
        .map_err(|error| match error {
            AuthorityError::Lost => claimed(),
            error => error.into(),
        })?;
    let (ha, uploads) = baseline(input, seed, &claim, &claimed, now, encrypted)?;
    input.authority.verify_writer(&claim)?;
    input.sets.ensure_owner(input.installation, now)?;
    let owner = owner_version(input)?.ok_or_else(mismatch)?;
    let authorize = || {
        if key.is_some() {
            preflight(input)?;
            check_guard(input, true)?;
            if owner_version(input)?.as_ref() != Some(&owner) {
                return Err(mismatch());
            }
        }
        input
            .authority
            .verify_writer(&claim)
            .map(|_| ())
            .map_err(ApiError::from)
    };
    let committed = input
        .sets
        .publish_ha_with_key(input.authority, &claim, &ha, &uploads, now, &authorize, key)
        .map_err(ApiError::from)?;
    recover(
        input,
        seed,
        &committed,
        local_receipt,
        key,
        receipt_digest,
        owner,
    )
}

pub(super) fn seed_digest(input: &Publish<'_>, seed: &SeedReceipt) -> Result<String, ApiError> {
    let (_, path) = paths(input.staging, input.seed_id)?;
    let bytes = read_regular_within(&path, MAX_BYTES)?.ok_or_else(mismatch)?;
    if serde_json::from_slice::<SeedReceipt>(&bytes).as_ref().ok() != Some(seed) {
        return Err(mismatch());
    }
    Ok(sha256_hex(&bytes))
}

fn seed_bundle(input: &Publish<'_>, seed: &SeedReceipt, now: u64) -> Result<Upload, ApiError> {
    let config = recovery_bundle::capture(
        &admin::AdminState::default(),
        &webhooks::Dispatcher::default(),
        now,
    )?;
    let bundle = recovery_bundle::bundle(
        config,
        input.installation,
        Some(seed.lineage),
        &seed.database_digest,
        input.policy.clone(),
        None,
        now,
    );
    Ok(Upload::bytes(
        cloud::ROLE_BUNDLE,
        serde_json::to_vec_pretty(&bundle).map_err(internal)?,
    ))
}

fn baseline(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    claim: &Claim,
    claimed: &Observed,
    now: u64,
    encrypted: Option<(&EncryptionKey, Vec<u8>)>,
) -> Result<(HaManifest, Vec<Upload>), ApiError> {
    let (verification, detail, header, database) = if let Some((key, bytes)) = encrypted {
        // Summarize and upload the exact bounded bytes that opened with the retained key.
        let mut file = std::io::Cursor::new(&bytes);
        let header = crate::format::read_log_header(&mut file, Some(key))?;
        let summary = crate::format::summarize_known(&mut file, header.cipher.as_ref())?;
        let detail = maintenance::complete_detail(&summary)?;
        let verification = maintenance::Verification {
            inspection: detail.inspection.clone(),
            bytes: header.length,
            crc32: crate::format::crc32_update(0, &bytes),
        };
        (
            verification,
            detail,
            Some(sha256_hex(&header.raw)),
            Upload::bytes(cloud::ROLE_DATABASE, bytes),
        )
    } else {
        let (path, _) = paths(input.staging, input.seed_id)?;
        let (verification, detail) = maintenance::verify_summary(&path, None)?;
        (
            verification,
            detail,
            None,
            Upload::file(cloud::ROLE_DATABASE, path).map_err(internal)?,
        )
    };
    if database.sha256 != seed.database_digest {
        return Err(unverified());
    }
    let uploads = vec![database, seed_bundle(input, seed, now)?];
    let set_id = cloud::new_set_id(now)?;
    let mut manifest = cloud::Manifest::new(
        &set_id,
        input.installation,
        now,
        &verification,
        &detail,
        &uploads,
        input.policy.clone(),
    );
    let schema = if header.is_some() {
        manifest.encrypted = true;
        manifest.database.header_sha256 = header;
        cloud::HA_ENCRYPTED_MANIFEST_SCHEMA
    } else {
        "vlite.cloud-backup-ha-manifest/1"
    };
    Ok((
        HaManifest {
            schema: schema.into(),
            authority: cloud::HaIdentity {
                writer_id: claim.writer_id.clone(),
                epoch: claim.epoch,
                scope_id: claimed.record.scope_id.clone(),
                lineage: claimed.record.lineage.clone(),
            },
            manifest,
        },
        uploads,
    ))
}

fn recovery_error(error: cloud::HaPublicationError) -> ApiError {
    let error = ApiError::from(error);
    match error.code {
        "writer_authority_invalid"
        | "cloud_set_corrupt"
        | "cloud_object_invalid"
        | "cloud_object_not_found" => mismatch(),
        // Seed review B3: metadata beyond its bound is corrupt, not a store
        // outage. The store reports it only as this exact error (its
        // `StoreError::TooLarge`). CR-S5-8 asks `resolve_ha_baseline` to
        // report it as `cloud_set_corrupt`, after which this arm is unused.
        "cloud_store_failed" if error.message == "the cloud object is larger than expected" => {
            mismatch()
        }
        _ => error,
    }
}

fn recover(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    expected: &Observed,
    local_receipt: bool,
    key: Option<&EncryptionKey>,
    receipt_digest: String,
    owner: String,
) -> Result<PublishReceipt, ApiError> {
    let (observed, _, ha) = input
        .sets
        .resolve_ha_baseline(input.authority)
        .map_err(recovery_error)?
        .ok_or_else(mismatch)?;
    let record = &observed.record;
    let manifest = &ha.manifest;
    let head = record.head.as_ref().ok_or_else(mismatch)?;
    let database: Vec<_> = manifest
        .objects
        .iter()
        .filter(|object| object.role == cloud::ROLE_DATABASE)
        .collect();
    // A transfer or head advance during readback cannot produce our receipt.
    if observed.etag.trim().is_empty()
        || &observed != expected
        || record.base.is_some()
        || record.phase != Phase::Serving
        || record.writer_id.as_ref() != Some(&ha.authority.writer_id)
        || record.epoch != ha.authority.epoch
        || ha.authority.scope_id != input.scope
        || ha.authority.lineage != cloud::lineage_hex(seed.lineage)
        || manifest.source_lineage.as_ref() != Some(&cloud::lineage_hex(seed.lineage))
        || manifest.encrypted != input.config.encrypted()
        || manifest.database.format_version != 5
        || manifest.database.dimensions != input.config.dimensions
        || manifest.database.live_records != 0
        // Seed review B2: the head is the seed's own baseline, unextended:
        // the manifest's one database object is the verified seed's, and the
        // head has no index. For an unindexed head the archive already binds
        // the head's chain digest and sequence to that object and its commits.
        || !matches!(database.as_slice(), [object] if object.sha256 == seed.database_digest
            && object.bytes == manifest.database.bytes)
        || head.index_sha256.is_some()
    {
        return Err(mismatch());
    }
    if let Some(key) = key {
        let (path, _) = paths(input.staging, input.seed_id)?;
        let bytes = read_regular_within(&path, MAX_BYTES)?.ok_or_else(mismatch)?;
        let database = Upload::bytes(cloud::ROLE_DATABASE, bytes);
        if database.sha256 != seed.database_digest {
            return Err(mismatch());
        }
        database
            .check_database(manifest, Some(key))
            .map_err(|_| mismatch())?;
        if &manifest.policy != input.policy {
            return Err(mismatch());
        }
        let bundle = seed_bundle(input, seed, manifest.created_unix_ms)?;
        for upload in [&database, &bundle] {
            input
                .sets
                .confirm_upload(manifest, upload)
                .map_err(|error| recovery_error(error.into()))?;
        }
        preflight(input)?;
        check_guard(input, true)?;
    }
    if seed_digest(input, seed)? != receipt_digest
        || owner_version(input)? != Some(owner)
        || input.authority.read()? != observed
    {
        return Err(mismatch());
    }
    let receipt = PublishReceipt {
        schema: "vlite.tenant-seed-publish-receipt/1".into(),
        seed_receipt_digest: receipt_digest,
        writer_id: ha.authority.writer_id,
        epoch: record.epoch,
        head: head.clone(),
    };
    if local_receipt {
        write_receipt(input, &receipt)?;
    }
    Ok(receipt)
}

/// Refuse an unusable seed or a previously used prefix before the Create
/// irrevocably selects this path. Publication repeats these checks.
pub(super) fn check_fresh(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    source: &dyn SeedKeySource,
) -> Result<(), ApiError> {
    preflight(input)?;
    if present(&publication_path(input))? {
        return Err(mismatch());
    }
    super::no_readers_authorization::pristine_history(input)
        .map_err(super::no_readers_authorization::api)?;
    let key = resolve_key(input.config, source)?.ok_or_else(unverified)?;
    let (local, _) = verified(
        input.staging,
        input.seed_id,
        input.config,
        Some(&key),
        Some((MAX_BYTES, unverified)),
    )?;
    if local != *seed {
        return Err(unverified());
    }
    Ok(())
}

/// Local receipt only. The capacity trial must reject an incompatible
/// volume before downloading objects, and confirm the full seed before
/// returning any measurement.
pub(super) fn stored_publication(
    input: &Publish<'_>,
    seed: &SeedReceipt,
) -> Result<PublishReceipt, ApiError> {
    preflight(input)?;
    let receipt = read_publication(input)?;
    if receipt.schema != "vlite.tenant-seed-publish-receipt/1"
        || receipt.epoch != 1
        || receipt.head.epoch != receipt.epoch
        || receipt.seed_receipt_digest != seed_digest(input, seed)?
        || receipt.head.chain_sha256 != seed.database_digest
        || receipt.head.index_sha256.is_some()
    {
        return Err(mismatch());
    }
    Ok(receipt)
}

/// Observe the already published seed even after its head became the
/// successor's base. Return its authenticated log header for sizing the
/// first followers. No claim, guard transition, upload or local repair.
pub(super) fn confirmed_seed(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    source: &dyn SeedKeySource,
) -> Result<(PublishReceipt, Vec<u8>), ApiError> {
    let receipt = stored_publication(input, seed)?;
    let key = resolve_key(input.config, source)?.ok_or_else(unverified)?;
    let (local, bytes) = verified(
        input.staging,
        input.seed_id,
        input.config,
        Some(&key),
        Some((MAX_BYTES, unverified)),
    )?;
    let header = crate::format::read_log_header(&mut std::io::Cursor::new(&bytes), Some(&key))?.raw;
    let archive = input.sets.open_archive_ha_at(&receipt.head)?;
    let manifest = &archive.manifest.manifest;
    let identity = &archive.manifest.authority;
    if local != *seed
        || !manifest.encrypted
        || manifest.database.header_sha256.as_ref() != Some(&sha256_hex(&header))
        || &manifest.policy != input.policy
        || identity.epoch != receipt.epoch
        || identity.writer_id != receipt.writer_id
        || identity.scope_id != input.scope
        || identity.lineage != cloud::lineage_hex(seed.lineage)
        || manifest.installation_id != input.installation
    {
        return Err(mismatch());
    }
    let bundle = seed_bundle(input, seed, manifest.created_unix_ms)?;
    input
        .sets
        .confirm_upload(manifest, &Upload::bytes(cloud::ROLE_DATABASE, bytes))?;
    input.sets.confirm_upload(manifest, &bundle)?;
    preflight(input)?;
    if read_publication(input)? != receipt
        || seed_digest(input, seed)? != receipt.seed_receipt_digest
    {
        return Err(mismatch());
    }
    Ok((receipt, header))
}

fn publication_path(input: &Publish<'_>) -> PathBuf {
    input
        .staging
        .join(format!("{}.seed-publish-receipt.json", input.seed_id))
}

fn read_publication(input: &Publish<'_>) -> Result<PublishReceipt, ApiError> {
    let bytes = read_regular_within(&publication_path(input), 64 * 1024)
        .map_err(|error| {
            if error.code == "seed_artifact_unverified" {
                mismatch()
            } else {
                error
            }
        })?
        .ok_or_else(mismatch)?;
    serde_json::from_slice(&bytes).map_err(|_| mismatch())
}

fn write_receipt(input: &Publish<'_>, receipt: &PublishReceipt) -> Result<(), ApiError> {
    let path = publication_path(input);
    let mut body = serde_json::to_vec(receipt).map_err(internal)?;
    body.push(b'\n');
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let found = read_publication(input)?;
            return if found == *receipt {
                Ok(())
            } else {
                Err(mismatch())
            };
        }
        Err(_) => return Err(failed()),
    };
    file.write_all(&body)
        .and_then(|()| file.sync_all())
        .map_err(|_| failed())?;
    drop(file);
    sync_directory(input.staging)
}
