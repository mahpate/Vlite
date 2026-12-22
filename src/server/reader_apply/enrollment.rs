//! Authenticated, claim-scoped strict reader enrollment.

use super::{ApiError, EnrollmentTarget};
use crate::server::{authority, cloud_backup as cloud};
use crate::server::{writer_authority::image, writer_fence::first_head};

#[derive(Clone, Default)]
pub(in crate::server) struct Expect {
    pub lifecycle: Option<authority::Record>,
    pub route_binding_generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(in crate::server) struct ObjectBinding {
    pub name: String,
    pub sha256: String,
    pub etag: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub(in crate::server) struct EnrollmentBinding {
    pub epoch: u64,
    pub writer_id: String,
    pub claim: ObjectBinding,
    pub first_head: ObjectBinding,
    pub authority_revision: String,
    pub authority_etag: String,
    pub target_sha256: String,
}

#[cfg_attr(not(test), allow(dead_code))] // K2b/K3 consume the retained binding and reverify.
#[derive(Clone)]
pub(in crate::server) struct VerifiedEnrollment {
    target: EnrollmentTarget,
    writer_claim: image::Receipt,
    binding: EnrollmentBinding,
    archive_target_bytes: Vec<u8>,
    expect: Expect,
}

#[cfg_attr(not(test), allow(dead_code))]
impl VerifiedEnrollment {
    pub(in crate::server) fn target(&self) -> &EnrollmentTarget {
        &self.target
    }

    pub(in crate::server) fn writer_claim(&self) -> &image::Receipt {
        &self.writer_claim
    }

    pub(in crate::server) fn binding(&self) -> &EnrollmentBinding {
        &self.binding
    }

    pub(in crate::server) fn reverify(&self, port: &cloud::Sets) -> Result<(), ApiError> {
        let next = verify(
            port,
            &self.target.authority_prefix,
            &self.archive_target_bytes,
            self.expect.clone(),
        )
        .map_err(|_| stale())?;
        if next.target != self.target {
            return Err(stale());
        }
        Ok(())
    }
}

fn unproven(message: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "reader_enrollment_unproven",
        message,
    )
}

fn stale() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "reader_enrollment_stale",
        "strict enrollment evidence moved",
    )
}

#[cfg_attr(not(test), allow(dead_code))] // Shared controller entry point for K2b.
pub(in crate::server) fn verify(
    store: &cloud::Sets,
    prefix: &str,
    archive_target_bytes: &[u8],
    expect: Expect,
) -> Result<VerifiedEnrollment, ApiError> {
    let observed = store
        .read_authority()?
        .ok_or_else(|| ApiError::from(authority::AuthorityError::Missing))?;
    verify_observed(store, prefix, archive_target_bytes, expect, &observed)
}

pub(super) fn verify_observed(
    store: &cloud::Sets,
    prefix: &str,
    archive_target_bytes: &[u8],
    expect: Expect,
    observed: &authority::Observed,
) -> Result<VerifiedEnrollment, ApiError> {
    let record = &observed.record;
    if record.writer_profile != Some(authority::WriterProfile::DisposableV1) {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "reader_profile_mismatch",
            "strict enrollment requires disposable-v1",
        ));
    }
    if record.phase != authority::Phase::Serving
        || record.head.is_none()
        || record.writer_id.is_none()
    {
        return Err(unproven("strict enrollment requires a Serving claim"));
    }
    let (objects, actual_prefix) = store.coordination();
    if prefix != actual_prefix || archive_target_bytes.len() > 65_536 {
        return Err(unproven("strict enrollment locator differs"));
    }
    let archive: cloud::Target = serde_json::from_slice(archive_target_bytes)
        .map_err(|_| unproven("invalid archive target"))?;
    archive
        .validate()
        .map_err(|_| unproven("invalid archive target"))?;
    let claim_name = image::coordination_name(prefix, record.epoch, "claim.json");
    let first_name = first_head::first_head_name(prefix, record.epoch);
    let claim_blob = objects
        .get(&claim_name, 65_536)
        .map_err(|_| unproven("claim receipt unavailable"))?;
    if claim_blob.bytes.len() > 65_536 {
        return Err(unproven("claim receipt exceeds 64 KiB"));
    }
    let claim = image::decode_claim_receipt(&claim_blob.bytes)
        .map_err(|_| unproven("invalid claim receipt"))?;
    let attempt = &claim.attempt;
    let base_matches = |base: Option<&authority::HeadRef>| {
        base.is_some_and(|base| {
            base.epoch == attempt.base.epoch
                && base.set_id == attempt.base.set_id
                && base.sequence == attempt.base.sequence
                && base.manifest_sha256 == attempt.base.manifest_sha256
        })
    };
    if claim.claim_epoch != record.epoch
        || attempt.epoch != record.epoch
        || Some(claim.writer_id.as_str()) != record.writer_id.as_deref()
        || attempt.installation_id != record.installation_id
        || attempt.scope_id != record.scope_id
        || attempt.lineage != record.lineage
        || !base_matches(record.base.as_ref())
        || archive.prefix != prefix
        || attempt.target.prefix != prefix
        || attempt.target.account != archive.account
        || attempt.target.container != archive.container
        || attempt
            .target
            .coordination_container
            .as_ref()
            .unwrap_or(&attempt.target.container)
            != archive
                .coordination_container
                .as_ref()
                .unwrap_or(&archive.container)
        || attempt.target.endpoint != archive.endpoint
    {
        return Err(unproven(
            "claim receipt differs from live claim or archive locator",
        ));
    }
    let first_blob = objects
        .get(&first_name, 65_536)
        .map_err(|_| unproven("first-head receipt unavailable"))?;
    let first = first_head::decode_first_head(&first_blob.bytes)
        .map_err(|_| unproven("invalid first-head receipt"))?;
    let claim_sha = cloud::sha_hex(&claim_blob.bytes);
    if first.epoch != record.epoch
        || first.writer_id != claim.writer_id
        || first.attempt_nonce != attempt.nonce
        || first.claim_receipt_sha256 != claim_sha
        || first.head.sequence != attempt.base.sequence
        || first.head.index_sha256.is_some()
    {
        return Err(unproven("first head differs from claim receipt"));
    }
    if expect.route_binding_generation != first.memory_binding_generation
        || expect.lifecycle.as_ref().is_some_and(|transfer| {
            transfer.epoch != record.epoch
                || transfer.revision != attempt.revision
                || !base_matches(transfer.base.as_ref())
        })
    {
        return Err(unproven("strict enrollment lifecycle or route differs"));
    }
    let anchor = &first.head;
    let target = EnrollmentTarget {
        schema: EnrollmentTarget::SCHEMA.into(),
        archive_target_sha256: cloud::sha_hex(archive_target_bytes),
        authority_prefix: prefix.into(),
        installation_id: record.installation_id.clone(),
        scope_id: record.scope_id.clone(),
        lineage: record.lineage.clone(),
        epoch: record.epoch,
        writer_id: claim.writer_id.clone(),
        claim_revision: claim.claim_revision.clone(),
        startup_attempt_nonce: attempt.nonce.clone(),
        receipt_sha256: claim_sha,
        receipt_etag: claim_blob.etag,
        first_head_sha256: cloud::sha_hex(&first_blob.bytes),
        first_head_etag: first_blob.etag,
        source_revision: attempt.revision.clone(),
        source_etag: attempt.etag.clone(),
        baseline_set_id: anchor.set_id.clone(),
        baseline_manifest_sha256: anchor.manifest_sha256.clone(),
        selected_head: super::EnrollmentHead {
            epoch: anchor.epoch,
            set_id: anchor.set_id.clone(),
            manifest_sha256: anchor.manifest_sha256.clone(),
            index_sha256: anchor.index_sha256.clone(),
            sequence: anchor.sequence,
            chain_sha256: anchor.chain_sha256.clone(),
        },
        memory_binding_generation: first.memory_binding_generation,
    };
    target
        .validate_bytes(archive_target_bytes)
        .map_err(|_| unproven("invalid derived strict target"))?;
    target
        .resolve(store, Some(observed))
        .map_err(|_| unproven("strict enrollment archive claim differs"))?;
    target
        .recheck(store, record.head.as_ref().expect("checked head"))
        .map_err(|_| stale())?;
    let binding = EnrollmentBinding {
        epoch: target.epoch,
        writer_id: target.writer_id.clone(),
        claim: ObjectBinding {
            name: claim_name,
            sha256: target.receipt_sha256.clone(),
            etag: target.receipt_etag.clone(),
        },
        first_head: ObjectBinding {
            name: first_name,
            sha256: target.first_head_sha256.clone(),
            etag: target.first_head_etag.clone(),
        },
        authority_revision: record.revision.clone(),
        authority_etag: observed.etag.clone(),
        target_sha256: cloud::sha_hex(
            &serde_json::to_vec(&target).map_err(|_| unproven("cannot encode strict target"))?,
        ),
    };
    Ok(VerifiedEnrollment {
        target,
        writer_claim: claim,
        binding,
        archive_target_bytes: archive_target_bytes.to_vec(),
        expect,
    })
}

#[cfg(test)]
pub(in crate::server) mod tests {
    use super::*;
    use crate::server::{
        cloud_backup::{Cond, ObjectStore, Upload, fake},
        cloud_recovery::tests::{Env, setup_ha_profiled},
        writer_authority::image,
        writer_fence::first_head::{FirstHead, first_head_name},
    };

    pub(in crate::server) fn setup_strict_ha() -> (Env, authority::AuthorityStore, authority::Claim)
    {
        let (mut env, authority, _) =
            setup_ha_profiled(Some(authority::WriterProfile::DisposableV1));
        let current = authority.read().unwrap();
        let old = env
            .sets
            .open_archive_ha_at(current.record.head.as_ref().unwrap())
            .unwrap();
        let prepared = authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        let (claim, _) = authority.claim(&prepared, 2_000).unwrap();
        let mut manifest = old.manifest;
        let uploads: Vec<_> = manifest
            .manifest
            .objects
            .iter()
            .map(|entry| {
                Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    env.data
                        .raw(&format!(
                            "vlite/prod/sets/{}/objects/{}",
                            manifest.manifest.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        manifest.manifest.set_id = cloud::new_set_id(2_000).unwrap();
        manifest.authority.epoch = claim.epoch;
        manifest.authority.writer_id = claim.writer_id.clone();
        env.sets
            .publish_ha(&authority, &claim, &manifest, &uploads, 2_000, &fake::open)
            .unwrap();
        env.set_id = manifest.manifest.set_id;
        (env, authority, claim)
    }

    pub(in crate::server) fn fixture() -> (Env, authority::AuthorityStore, Vec<u8>) {
        let (env, authority, _) = setup_strict_ha();
        let bytes = serde_json::to_vec(&serde_json::json!({
            "account":"archive", "container":"data", "coordination_container":"coordination",
            "prefix":"vlite/prod/"
        }))
        .unwrap();
        publish(&env, &bytes);
        (env, authority, bytes)
    }

    pub(in crate::server) fn publish(env: &Env, bytes: &[u8]) {
        let observed = env.sets.read_authority().unwrap().unwrap();
        let record = &observed.record;
        let base = record.base.as_ref().unwrap();
        let claim = serde_json::to_vec(&image::Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: image::AttemptRecord {
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                target: serde_json::from_slice(bytes).unwrap(),
                epoch: record.epoch,
                nonce: "b".repeat(32),
                revision: "a".repeat(32),
                etag: "\"source\"".into(),
                base: image::BaseRef {
                    set_id: base.set_id.clone(),
                    epoch: base.epoch,
                    sequence: base.sequence,
                    manifest_sha256: base.manifest_sha256.clone(),
                },
            },
            writer_id: record.writer_id.clone().unwrap(),
            claim_epoch: record.epoch,
            claim_revision: "c".repeat(32),
            claimed_unix_ms: 2_000,
        })
        .unwrap();
        image::decode_claim_receipt(&claim).unwrap();
        let mut head = record.head.clone().unwrap();
        let archive = env.sets.open_archive_ha_at(&head).unwrap();
        head.index_sha256 = None;
        head.sequence = archive.manifest.manifest.database.commits;
        head.chain_sha256 = archive
            .manifest
            .manifest
            .objects
            .iter()
            .find(|entry| entry.role == cloud::ROLE_DATABASE)
            .unwrap()
            .sha256
            .clone();
        let first = FirstHead {
            schema: "vlite.writer-first-head/1".into(),
            epoch: record.epoch,
            writer_id: record.writer_id.clone().unwrap(),
            attempt_nonce: "b".repeat(32),
            claim_receipt_sha256: cloud::sha_hex(&claim),
            head,
            head_revision: record.revision.clone(),
            head_etag: observed.etag,
            memory_binding_generation: 0,
        }
        .encode()
        .unwrap();
        env.meta
            .put(
                &image::coordination_name("vlite/prod/", record.epoch, "claim.json"),
                &claim,
                Cond::Create,
            )
            .unwrap();
        env.meta
            .put(
                &first_head_name("vlite/prod/", record.epoch),
                &first,
                Cond::Create,
            )
            .unwrap();
    }

    #[test]
    fn enrollment_verify_derives_the_v2_target_from_authentic_records() {
        let (env, _, bytes) = fixture();
        let verified = verify(&env.sets, "vlite/prod/", &bytes, Expect::default())
            .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
        let target = verified.target();
        assert_eq!(target.schema, EnrollmentTarget::SCHEMA);
        assert_eq!(target.epoch, 2);
        assert_eq!(target.startup_attempt_nonce, "b".repeat(32));
        assert_eq!(target.source_revision, "a".repeat(32));
        assert_eq!(target.claim_revision, "c".repeat(32));
        assert_eq!(verified.binding().claim.sha256, target.receipt_sha256);
        verified.reverify(&env.sets).unwrap();
        let mut transfer = env.sets.read_authority().unwrap().unwrap().record;
        transfer.revision = target.source_revision.clone();
        verify(
            &env.sets,
            "vlite/prod/",
            &bytes,
            Expect {
                lifecycle: Some(transfer),
                route_binding_generation: 0,
            },
        )
        .unwrap_or_else(|e| panic!("{}", e.message));
    }

    #[test]
    fn enrollment_verify_refuses_forged_replayed_stale_or_missing_linkage() {
        for case in [
            "nonce",
            "chain",
            "sequence",
            "tenant",
            "epoch",
            "locator",
            "base",
            "missing-claim",
            "missing-first",
            "marker",
            "recovering",
            "route",
            "lifecycle",
            "lifecycle-epoch",
            "lifecycle-base",
            "rewrite",
            "rewrite-first",
            "move",
            "during",
            "large-claim",
            "large-first",
            "invalid-claim",
            "invalid-first",
        ] {
            let (env, authority, bytes) = fixture();
            let verified = verify(&env.sets, "vlite/prod/", &bytes, Expect::default())
                .unwrap_or_else(|e| panic!("{}: {}", e.code, e.message));
            let mut expect = Expect::default();
            let claim_name = image::coordination_name("vlite/prod/", 2, "claim.json");
            let first_name = first_head_name("vlite/prod/", 2);
            match case {
                "nonce" | "chain" | "sequence" => {
                    let blob = env.meta.get(&first_name, 65_536).unwrap();
                    let mut first =
                        crate::server::writer_fence::first_head::decode_first_head(&blob.bytes)
                            .unwrap();
                    match case {
                        "nonce" => first.attempt_nonce = "d".repeat(32),
                        "chain" => first.claim_receipt_sha256 = "e".repeat(64),
                        _ => first.head.sequence += 1,
                    }
                    env.meta
                        .put(
                            &first_name,
                            &first.encode().unwrap(),
                            Cond::Match(&blob.etag),
                        )
                        .unwrap();
                }
                "tenant" | "epoch" | "locator" | "base" => {
                    let blob = env.meta.get(&claim_name, 65_536).unwrap();
                    let mut claim = image::decode_claim_receipt(&blob.bytes).unwrap();
                    match case {
                        "tenant" => claim.attempt.scope_id = "another".into(),
                        "epoch" => {
                            claim.attempt.epoch += 1;
                            claim.claim_epoch += 1;
                        }
                        "locator" => claim.attempt.target.container = "other".into(),
                        _ => claim.attempt.base.sequence += 1,
                    }
                    let changed = serde_json::to_vec(&claim).unwrap();
                    env.meta
                        .put(&claim_name, &changed, Cond::Match(&blob.etag))
                        .unwrap();
                    // Keep the chain authentic to isolate the claim-to-authority checks.
                    let blob = env.meta.get(&first_name, 65_536).unwrap();
                    let mut first =
                        crate::server::writer_fence::first_head::decode_first_head(&blob.bytes)
                            .unwrap();
                    first.claim_receipt_sha256 = cloud::sha_hex(&changed);
                    env.meta
                        .put(
                            &first_name,
                            &first.encode().unwrap(),
                            Cond::Match(&blob.etag),
                        )
                        .unwrap();
                }
                "missing-claim" => {
                    env.meta.delete(&claim_name).unwrap();
                }
                "missing-first" => {
                    env.meta.delete(&first_name).unwrap();
                }
                "marker" | "recovering" => {
                    let blob = env.meta.get("vlite/prod/authority.json", 65_536).unwrap();
                    let mut record = authority.read().unwrap().record;
                    if case == "marker" {
                        record.writer_profile = None;
                    } else {
                        record.phase = authority::Phase::Recovering;
                        record.head = None;
                    }
                    env.meta
                        .put(
                            "vlite/prod/authority.json",
                            &serde_json::to_vec(&record).unwrap(),
                            Cond::Match(&blob.etag),
                        )
                        .unwrap();
                }
                "route" => expect.route_binding_generation = 1,
                "lifecycle" | "lifecycle-epoch" | "lifecycle-base" => {
                    let mut record = authority.read().unwrap().record;
                    match case {
                        "lifecycle" => record.revision = "f".repeat(32),
                        "lifecycle-epoch" => record.epoch += 1,
                        _ => record.base.as_mut().unwrap().sequence += 1,
                    }
                    if case != "lifecycle" {
                        record.revision = "a".repeat(32);
                    }
                    expect.lifecycle = Some(record);
                }
                "rewrite" | "rewrite-first" => {
                    let name = if case == "rewrite" {
                        &claim_name
                    } else {
                        &first_name
                    };
                    let blob = env.meta.get(name, 65_536).unwrap();
                    env.meta
                        .put(name, &blob.bytes, Cond::Match(&blob.etag))
                        .unwrap();
                    assert_eq!(
                        verified.reverify(&env.sets).unwrap_err().code,
                        "reader_enrollment_stale"
                    );
                    continue;
                }
                "large-claim" | "large-first" | "invalid-claim" | "invalid-first" => {
                    let name = if case.ends_with("claim") {
                        &claim_name
                    } else {
                        &first_name
                    };
                    env.meta.set_raw(
                        name,
                        &vec![b'x'; if case.starts_with("large") { 65_537 } else { 1 }],
                    );
                }
                "during" => {
                    let (objects, prefix) = env.sets.coordination();
                    env.meta.hook(fake::Op::Get, "first-head.json", move || {
                        let authority = authority::AuthorityStore::new(objects, prefix);
                        let current = authority.read().unwrap();
                        authority
                            .prepare_transfer(
                                &current,
                                current.record.epoch,
                                &current.record.revision,
                            )
                            .unwrap();
                    });
                    assert_eq!(
                        verify(&env.sets, "vlite/prod/", &bytes, expect)
                            .err()
                            .unwrap()
                            .code,
                        "reader_enrollment_stale"
                    );
                    continue;
                }
                "move" => {
                    let current = authority.read().unwrap();
                    authority
                        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                        .unwrap();
                }
                _ => unreachable!(),
            }
            assert!(
                verify(&env.sets, "vlite/prod/", &bytes, expect).is_err(),
                "accepted {case}"
            );
        }
    }
}
