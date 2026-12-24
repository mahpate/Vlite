use super::*;
use crate::server::authority::{HeadRef, Observed, Phase};

/// A full immutable archive position, not merely a sequence number.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentHead {
    pub epoch: u64,
    pub set_id: String,
    pub manifest_sha256: String,
    pub index_sha256: Option<String>,
    pub sequence: u64,
    pub chain_sha256: String,
}

impl EnrollmentHead {
    fn head(&self) -> HeadRef {
        HeadRef {
            epoch: self.epoch,
            set_id: self.set_id.clone(),
            manifest_sha256: self.manifest_sha256.clone(),
            index_sha256: self.index_sha256.clone(),
            sequence: self.sequence,
            chain_sha256: self.chain_sha256.clone(),
        }
    }
}

/// Claim-scoped projection authenticated against immutable producer receipts.
/// `archive_target_sha256` hashes the exact bytes of `target_file`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentTarget {
    pub schema: String,
    pub archive_target_sha256: String,
    pub authority_prefix: String,
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub epoch: u64,
    pub writer_id: String,
    pub claim_revision: String,
    pub startup_attempt_nonce: String,
    pub receipt_sha256: String,
    pub receipt_etag: String,
    pub first_head_sha256: String,
    pub first_head_etag: String,
    /// Audit context, not a required revision for future same-claim progress.
    pub source_revision: String,
    pub source_etag: String,
    pub baseline_set_id: String,
    pub baseline_manifest_sha256: String,
    pub selected_head: EnrollmentHead,
    /// Existing JSON-safe binding-set digest; zero denotes the empty set.
    pub memory_binding_generation: u64,
}

fn refused(detail: &str) -> ApiError {
    error("reader_apply_reseed_required", detail)
}

impl EnrollmentTarget {
    pub const SCHEMA: &str = "vlite.reader-enrollment/2";

    pub(super) fn authenticate(
        &self,
        sets: &Sets,
        observed: Option<&Observed>,
        file: &Path,
    ) -> Result<(), ApiError> {
        let observed = observed.ok_or_else(|| refused("strict enrollment requires authority"))?;
        let mut bytes = Vec::new();
        fs::File::open(file)
            .and_then(|file| file.take(65_537).read_to_end(&mut bytes))
            .map_err(|_| refused("cannot read strict archive target"))?;
        let verified = crate::server::reader_apply::enrollment::verify_observed(
            sets,
            &self.authority_prefix,
            &bytes,
            crate::server::reader_apply::enrollment::Expect {
                lifecycle: None,
                route_binding_generation: self.memory_binding_generation,
            },
            observed,
        )
        .map_err(|error| {
            refused(&format!(
                "strict enrollment receipts are unproven: {}",
                error.code
            ))
        })?;
        let actual = verified.target();
        if self.schema != actual.schema
            || self.archive_target_sha256 != actual.archive_target_sha256
            || self.authority_prefix != actual.authority_prefix
            || self.installation_id != actual.installation_id
            || self.scope_id != actual.scope_id
            || self.lineage != actual.lineage
            || self.epoch != actual.epoch
            || self.writer_id != actual.writer_id
            || self.claim_revision != actual.claim_revision
            || self.startup_attempt_nonce != actual.startup_attempt_nonce
            || self.receipt_sha256 != actual.receipt_sha256
            || self.receipt_etag != actual.receipt_etag
            || self.first_head_sha256 != actual.first_head_sha256
            || self.first_head_etag != actual.first_head_etag
            || self.source_revision != actual.source_revision
            || self.source_etag != actual.source_etag
            || self.baseline_set_id != actual.baseline_set_id
            || self.baseline_manifest_sha256 != actual.baseline_manifest_sha256
            || self.selected_head != actual.selected_head
            || self.memory_binding_generation != actual.memory_binding_generation
        {
            return Err(refused(
                "strict enrollment target differs from authenticated receipts",
            ));
        }
        Ok(())
    }

    pub(in crate::server::reader_apply) fn validate(&self, file: &Path) -> Result<(), ApiError> {
        self.validate_identity()?;
        let mut bytes = Vec::new();
        fs::File::open(file)
            .and_then(|file| file.take(65_537).read_to_end(&mut bytes))
            .map_err(|_| error("reader_apply_invalid", "cannot read strict archive target"))?;
        self.validate_bytes(&bytes)
    }

    /// Validates this projection against the exact archive-target bytes.
    /// Integrity and syntax only; the caller must establish trusted provenance.
    pub(in crate::server) fn validate_bytes(&self, bytes: &[u8]) -> Result<(), ApiError> {
        self.validate_identity()?;
        if bytes.len() > 65_536 || cloud::sha_hex(bytes) != self.archive_target_sha256 {
            return Err(error(
                "reader_apply_invalid",
                "strict archive target digest differs",
            ));
        }
        let target: cloud::Target = serde_json::from_slice(bytes)
            .map_err(|_| error("reader_apply_invalid", "invalid strict archive target"))?;
        target
            .validate()
            .map_err(|_| error("reader_apply_invalid", "invalid strict archive target"))?;
        if target.prefix != self.authority_prefix {
            return Err(error(
                "reader_apply_invalid",
                "strict authority locator differs",
            ));
        }
        Ok(())
    }

    fn validate_identity(&self) -> Result<(), ApiError> {
        if self.schema != Self::SCHEMA {
            return Err(error(
                "reader_apply_invalid",
                "unsupported strict enrollment target",
            ));
        }
        let hex = |value: &str, len| value.len() == len && cloud::lower_hex(value.as_bytes());
        let etag = |value: &str| {
            !value.is_empty() && value.len() <= 1024 && !value.bytes().any(|b| b.is_ascii_control())
        };
        let id = |value: &str| {
            (1..=128).contains(&value.len())
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let head = &self.selected_head;
        if !cloud::is_sha256(&self.archive_target_sha256)
            || !id(&self.installation_id)
            || !id(&self.scope_id)
            || !hex(&self.lineage, 16)
            || self.epoch == 0
            || !hex(&self.writer_id, 32)
            || !hex(&self.claim_revision, 32)
            || !hex(&self.startup_attempt_nonce, 32)
            || !cloud::is_sha256(&self.receipt_sha256)
            || !etag(&self.receipt_etag)
            || !cloud::is_sha256(&self.first_head_sha256)
            || !etag(&self.first_head_etag)
            || !hex(&self.source_revision, 32)
            || !etag(&self.source_etag)
            || !cloud::valid_set_id(&self.baseline_set_id)
            || !cloud::is_sha256(&self.baseline_manifest_sha256)
            || head.epoch != self.epoch
            || head.set_id != self.baseline_set_id
            || head.manifest_sha256 != self.baseline_manifest_sha256
            || !cloud::is_sha256(&head.chain_sha256)
            || head
                .index_sha256
                .as_deref()
                .is_some_and(|sha| !cloud::is_sha256(sha))
            || self.memory_binding_generation > (1_u64 << 53) - 1
        {
            return Err(error(
                "reader_apply_invalid",
                "invalid strict enrollment target",
            ));
        }
        Ok(())
    }

    pub(in crate::server::reader_apply) fn serving<'a>(
        &self,
        observed: Option<&'a Observed>,
    ) -> Result<&'a HeadRef, ApiError> {
        let observed = observed.ok_or_else(|| refused("strict enrollment requires authority"))?;
        let record = &observed.record;
        record.validate().map_err(ApiError::from)?;
        if record.writer_profile != Some(crate::server::authority::WriterProfile::DisposableV1)
            || record.installation_id != self.installation_id
            || record.scope_id != self.scope_id
            || record.lineage != self.lineage
            || record.epoch != self.epoch
            || record.writer_id.as_deref() != Some(self.writer_id.as_str())
            || record.phase != Phase::Serving
        {
            return Err(refused(
                "strict enrollment claim changed; re-enrollment required",
            ));
        }
        let head = record
            .head
            .as_ref()
            .ok_or_else(|| refused("strict enrollment requires a Serving head"))?;
        if head.epoch != self.epoch
            || (head.set_id == self.baseline_set_id
                && head.manifest_sha256 != self.baseline_manifest_sha256)
            || head.sequence < self.selected_head.sequence
        {
            return Err(refused(
                "strict enrollment baseline or head changed; re-enrollment required",
            ));
        }
        Ok(head)
    }

    /// Resolve from the already paired observation, never from a set listing or
    /// a second unpaired authority read. The recovery opener checks all hashes.
    pub(in crate::server::reader_apply) fn resolve(
        &self,
        sets: &Sets,
        observed: Option<&Observed>,
    ) -> Result<Record, ApiError> {
        let head = self.serving(observed)?;
        let (store, prefix) = sets.coordination();
        if prefix != self.authority_prefix {
            return Err(refused("strict enrollment archive locator differs"));
        }
        let selected = sets.open_archive_ha_at(head)?;
        let manifest = &selected.manifest;
        if manifest.manifest.installation_id != self.installation_id
            || manifest.authority.scope_id != self.scope_id
            || manifest.authority.lineage != self.lineage
            || manifest.authority.epoch != self.epoch
            || manifest.authority.writer_id != self.writer_id
        {
            return Err(refused("strict enrollment manifest claim differs"));
        }
        if head.set_id == self.baseline_set_id {
            Self::check_extension(sets, head, &self.selected_head.head())?;
        }
        let blob = store.get(
            &format!("{prefix}sets/{}/record.json", head.set_id),
            1024 * 1024,
        )?;
        let record: Record = serde_json::from_slice(&blob.bytes)
            .map_err(|_| refused("strict enrollment Published record is invalid"))?;
        if record.set_id != head.set_id
            || record.installation_id != self.installation_id
            || record.state != SetState::Published
            || record.manifest_sha256 != head.manifest_sha256
        {
            return Err(refused("strict enrollment Published record differs"));
        }
        Ok(record)
    }

    pub(super) fn check_extension(
        sets: &Sets,
        head: &HeadRef,
        anchor: &HeadRef,
    ) -> Result<(), ApiError> {
        let selected = sets.open_archive_ha_at(head)?;
        let previous = sets.open_archive_ha_at(anchor)?;
        if head.epoch != anchor.epoch
            || head.set_id != anchor.set_id
            || head.manifest_sha256 != anchor.manifest_sha256
            || head.sequence < anchor.sequence
            || selected.manifest != previous.manifest
            || !selected.checkpoints().starts_with(previous.checkpoints())
            || (head.sequence == anchor.sequence && head != anchor)
        {
            return Err(refused(
                "strict selected head does not extend the verified anchor",
            ));
        }
        Ok(())
    }

    pub(in crate::server::reader_apply) fn recheck(
        &self,
        sets: &Sets,
        selected: &HeadRef,
    ) -> Result<(), ApiError> {
        let observed = sets.read_authority()?;
        if self.serving(observed.as_ref())? != selected {
            return Err(refused(
                "strict enrollment head moved during verification; retry enrollment",
            ));
        }
        Ok(())
    }

    /// Only a verified extension of this selection can be retried in place.
    /// It is a floor for the next poll, not a freshness confirmation.
    pub(super) fn concurrent_checkpoint(
        &self,
        sets: &Sets,
        selected: &HeadRef,
    ) -> Result<Option<HeadRef>, ApiError> {
        let observed = sets.read_authority()?;
        let current = self.serving(observed.as_ref())?;
        if current == selected {
            return Ok(None);
        }
        Self::check_extension(sets, current, selected)?;
        Ok(Some(current.clone()))
    }
}
