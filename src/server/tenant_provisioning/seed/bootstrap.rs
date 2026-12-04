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
    input.policy.check().map_err(internal)?;
    super::no_readers_authorization::legacy_preflight(input)
        .map_err(super::no_readers_authorization::api)?;
    let seed = seed(input.staging, input.seed_id, input.config, None)?;
    publish_seed(input, &seed, true)
}

pub(super) fn publish_seed(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    legacy: bool,
) -> Result<PublishReceipt, ApiError> {
    let lineage = cloud::lineage_hex(seed.lineage);
    let observed = match input.authority.read() {
        Ok(observed) => observed,
        Err(AuthorityError::Missing) => match input.authority.create_profiled(
            input.installation,
            input.scope,
            &lineage,
            Some(WriterProfile::DisposableV1),
        ) {
            Ok(observed) => observed,
            Err(AuthorityError::Exists) => input.authority.read()?,
            Err(error) => return Err(error.into()),
        },
        Err(error) => return Err(error.into()),
    };
    identity(input, &observed, &lineage)?;
    let record = &observed.record;
    if record.phase == Phase::Serving && record.head.is_some() && record.base.is_none() {
        return recover(input, seed, &observed, legacy);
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
    input.guards.check_write_enable().map_err(|refusal| {
        let status = match refusal {
            super::super::guard::Refusal::Reserved
            | super::super::guard::Refusal::WriteDisabled => StatusCode::CONFLICT,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        ApiError::new(status, refusal.code(), refusal.message())
    })?;
    let now = admin::now_ms() as u64;
    let (claim, claimed) = input
        .authority
        .claim(&observed, now)
        .map_err(|error| match error {
            AuthorityError::Lost => claimed(),
            error => error.into(),
        })?;
    let (ha, uploads) = baseline(input, seed, &claim, &claimed, now)?;
    let authorize = || {
        input
            .authority
            .verify_writer(&claim)
            .map(|_| ())
            .map_err(ApiError::from)
    };
    authorize()?;
    input.sets.ensure_owner(input.installation, now)?;
    let committed = input
        .sets
        .publish_ha(input.authority, &claim, &ha, &uploads, now, &authorize)
        .map_err(ApiError::from)?;
    recover(input, seed, &committed, legacy)
}

fn baseline(
    input: &Publish<'_>,
    seed: &SeedReceipt,
    claim: &Claim,
    claimed: &Observed,
    now: u64,
) -> Result<(HaManifest, Vec<Upload>), ApiError> {
    let (path, _) = paths(input.staging, input.seed_id)?;
    let verification = maintenance::verify(&path)?;
    let detail = maintenance::inspect_detail(&path)?;
    let database = Upload::file(cloud::ROLE_DATABASE, path).map_err(internal)?;
    if database.sha256 != seed.database_digest {
        return Err(unverified());
    }
    let config = recovery_bundle::capture(
        &admin::AdminState::default(),
        &webhooks::Dispatcher::default(),
        now,
    )?;
    let bundle = recovery_bundle::bundle(
        config,
        input.installation,
        detail.lineage,
        &database.sha256,
        input.policy.clone(),
        None,
        now,
    );
    let uploads = vec![
        database,
        Upload::bytes(
            cloud::ROLE_BUNDLE,
            serde_json::to_vec_pretty(&bundle).map_err(internal)?,
        ),
    ];
    let set_id = cloud::new_set_id(now)?;
    let manifest = cloud::Manifest::new(
        &set_id,
        input.installation,
        now,
        &verification,
        &detail,
        &uploads,
        input.policy.clone(),
    );
    Ok((
        HaManifest {
            schema: "vlite.cloud-backup-ha-manifest/1".into(),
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
    legacy: bool,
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
    if record != &expected.record
        || record.base.is_some()
        || record.phase != Phase::Serving
        || record.writer_id.as_ref() != Some(&ha.authority.writer_id)
        || record.epoch != ha.authority.epoch
        || ha.authority.scope_id != input.scope
        || ha.authority.lineage != cloud::lineage_hex(seed.lineage)
        || manifest.source_lineage.as_ref() != Some(&cloud::lineage_hex(seed.lineage))
        || manifest.database.format_version != 5
        || manifest.database.dimensions != input.config.dimensions
        || manifest.database.live_records != 0
        // Seed review B2: the head is the seed's own baseline, unextended:
        // the manifest's one database object is the verified seed's, and the
        // head has no index. For an unindexed head the archive already binds
        // the head's chain digest and sequence to that object and its commits.
        || !matches!(database.as_slice(), [object] if object.sha256 == seed.database_digest)
        || head.index_sha256.is_some()
    {
        return Err(mismatch());
    }
    let (_, seed_path) = paths(input.staging, input.seed_id)?;
    let receipt = PublishReceipt {
        schema: "vlite.tenant-seed-publish-receipt/1".into(),
        seed_receipt_digest: sha256_hex(&read_regular(&seed_path)?),
        writer_id: ha.authority.writer_id,
        epoch: record.epoch,
        head: head.clone(),
    };
    if legacy {
        write_receipt(input, &receipt)?;
    }
    Ok(receipt)
}

fn write_receipt(input: &Publish<'_>, receipt: &PublishReceipt) -> Result<(), ApiError> {
    let path = input
        .staging
        .join(format!("{}.seed-publish-receipt.json", input.seed_id));
    let mut body = serde_json::to_vec(receipt).map_err(internal)?;
    body.push(b'\n');
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let bytes = read_regular_within(&path, 64 * 1024)
                .map_err(|error| {
                    if error.code == "seed_artifact_unverified" {
                        mismatch()
                    } else {
                        error
                    }
                })?
                .ok_or_else(mismatch)?;
            let found: PublishReceipt = serde_json::from_slice(&bytes).map_err(|_| mismatch())?;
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
