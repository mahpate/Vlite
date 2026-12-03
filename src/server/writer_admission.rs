//! Positive, claim-scoped evidence that the disposable writer's latch opened.
#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

use super::{
    attempt::{AttemptIdentity, ClaimLinkage},
    first_head::{self, FirstHead, Unpublished},
};
use crate::server::{
    authority::{self, HeadRef, Observed},
    cloud_backup::{self as cloud, ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::{
        contract::{PendingReason, ReceiptRef, StartupBinding},
        driver::{AdmissionPort, PortError},
    },
    reader_apply::enrollment,
    tenant_provisioning::TransferLanded,
    writer_authority::image,
};

pub(crate) const SCHEMA: &str = "vlite.writer-admission/1";
pub(crate) const MAX_BYTES: u64 = 64 * 1024;
// Equal to backup_policy::RETRY_MS; admission retries change logs, not status.
const RETRY: Duration = Duration::from_millis(30_000);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Record {
    pub schema: String,
    pub epoch: u64,
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub writer_id: String,
    pub attempt_nonce: String,
    pub claim_receipt_sha256: String,
    pub first_head_sha256: String,
    pub opened_head: HeadRef,
    pub opened_revision: String,
    pub opened_etag: String,
}

pub(crate) fn admission_name(prefix: &str, epoch: u64) -> String {
    image::coordination_name(prefix, epoch, "admission.json")
}

impl Record {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, &'static str> {
        let id = |id: &str| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let valid = self.schema == SCHEMA
            && id(&self.installation_id)
            && id(&self.scope_id)
            && self.lineage.len() == 16
            && cloud::lower_hex(self.lineage.as_bytes())
            && cloud::is_sha256(&self.first_head_sha256)
            && FirstHead {
                schema: first_head::SCHEMA.into(),
                epoch: self.epoch,
                writer_id: self.writer_id.clone(),
                attempt_nonce: self.attempt_nonce.clone(),
                claim_receipt_sha256: self.claim_receipt_sha256.clone(),
                head: self.opened_head.clone(),
                head_revision: self.opened_revision.clone(),
                head_etag: self.opened_etag.clone(),
                memory_binding_generation: 0,
            }
            .encode()
            .is_ok();
        if !valid {
            return Err("admission_invalid");
        }
        let bytes = serde_json::to_vec(self).map_err(|_| "admission_invalid")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("admission_invalid");
        }
        Ok(bytes)
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Result<Record, &'static str> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("admission_invalid");
    }
    let record: Record = serde_json::from_slice(bytes).map_err(|_| "admission_invalid")?;
    if record.encode()? != bytes {
        return Err("admission_invalid");
    }
    Ok(record)
}

#[derive(Default)]
pub(crate) enum RecordState {
    #[default]
    Unbuilt,
    Pending {
        bytes: Vec<u8>,
        last_attempt: Option<Instant>,
    },
    Published,
    Conflict,
    Unrecordable,
}

impl RecordState {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Unbuilt => "unbuilt",
            Self::Pending { .. } => "pending",
            Self::Published => "published",
            Self::Conflict => "conflict",
            Self::Unrecordable => "unrecordable",
        }
    }

    pub(crate) fn build(
        &mut self,
        identity: &AttemptIdentity,
        linkage: &ClaimLinkage,
        first_digest: Option<&str>,
        head: Option<&HeadRef>,
        observed: &Observed,
    ) -> Result<(), &'static str> {
        if !matches!(self, Self::Unbuilt) {
            return Ok(());
        }
        // A later baseline may open the latch, but only the opening read
        // can attest that this exact baseline still held the head.
        *self = Self::Unrecordable;
        if head.is_none() || observed.record.head.as_ref() != head {
            return Err("head_moved");
        }
        let bytes = Record {
            schema: SCHEMA.into(),
            epoch: identity.epoch,
            installation_id: identity.installation_id.clone(),
            scope_id: identity.scope_id.clone(),
            lineage: identity.lineage.clone(),
            writer_id: identity.writer_id.clone(),
            attempt_nonce: identity.attempt.hex(),
            claim_receipt_sha256: linkage.claim_receipt_sha256.clone(),
            first_head_sha256: first_digest.ok_or("first_head_missing")?.into(),
            opened_head: head.expect("checked head").clone(),
            opened_revision: observed.record.revision.clone(),
            opened_etag: observed.etag.clone(),
        }
        .encode()?;
        *self = Self::Pending {
            bytes,
            last_attempt: None,
        };
        Ok(())
    }

    pub(crate) fn pending(&mut self, now: Instant, paced: bool) -> Option<Vec<u8>> {
        let Self::Pending {
            bytes,
            last_attempt,
        } = self
        else {
            return None;
        };
        if paced && last_attempt.is_some_and(|last| now.saturating_duration_since(last) < RETRY) {
            return None;
        }
        *last_attempt = Some(now);
        Some(bytes.clone())
    }

    pub(crate) fn settle(&mut self, bytes: &[u8], result: Result<(), Unpublished>) -> bool {
        if !matches!(self, Self::Pending { bytes: pending, .. } if pending == bytes) {
            return false;
        }
        match result {
            Ok(()) => *self = Self::Published,
            Err(Unpublished::Conflict) => *self = Self::Conflict,
            Err(_) => {}
        }
        true
    }
}

pub(crate) fn publish(
    store: &dyn ObjectStore,
    name: &str,
    bytes: &[u8],
) -> Result<(), Unpublished> {
    first_head::publish(store, name, bytes)
}

fn pending(category: &str, subject: &str) -> PortError {
    PortError::Pending(PendingReason {
        category: category.into(),
        subject: subject.into(),
    })
}

/// Read-only E5 adapter. E7 owns its production construction.
pub(in crate::server) struct Adapter {
    sets: cloud::Sets,
    archive_target_bytes: Vec<u8>,
    lifecycle: authority::Record,
    route_binding_generation: u64,
}

impl Adapter {
    pub(in crate::server) fn new(
        sets: cloud::Sets,
        archive_target_bytes: Vec<u8>,
        lifecycle: authority::Record,
        route_binding_generation: u64,
    ) -> Self {
        Self {
            sets,
            archive_target_bytes,
            lifecycle,
            route_binding_generation,
        }
    }

    fn authority(&self, startup: &StartupBinding) -> Result<Observed, PortError> {
        let observed = self
            .sets
            .read_authority()
            .map_err(|_| pending("Unreadable", "authority"))?
            .ok_or_else(|| pending("Missing", "authority"))?;
        let record = &observed.record;
        if record.epoch > startup.epoch {
            return Err(PortError::Refused(
                authority::AuthorityError::Fenced {
                    observed_epoch: record.epoch,
                }
                .into(),
            ));
        }
        if record.epoch < startup.epoch
            || record.writer_profile != Some(authority::WriterProfile::DisposableV1)
            || record.writer_id.as_deref() != Some(startup.writer.as_str())
        {
            return Err(pending("Invalid", "authority"));
        }
        if record.phase != authority::Phase::Serving
            || !record
                .head
                .as_ref()
                .is_some_and(|head| head.epoch == startup.epoch)
        {
            return Err(pending("Changed", "authority"));
        }
        Ok(observed)
    }

    fn read(&self, name: &str) -> Result<cloud::Blob, PortError> {
        let (objects, _) = self.sets.coordination();
        objects.get(name, MAX_BYTES).map_err(|error| {
            pending(
                match error {
                    StoreError::NotFound => "Missing",
                    StoreError::TooLarge => "Invalid",
                    _ => "Unreadable",
                },
                name,
            )
        })
    }

    fn observe_first_head(&self, startup: &StartupBinding) -> Result<StartupBinding, PortError> {
        self.authority(startup)?;
        let (_, prefix) = self.sets.coordination();
        let verified = enrollment::verify(
            &self.sets,
            &prefix,
            &self.archive_target_bytes,
            enrollment::Expect {
                lifecycle: Some(self.lifecycle.clone()),
                route_binding_generation: self.route_binding_generation,
            },
        )
        .map_err(|error| {
            pending(
                if error.code == "reader_enrollment_stale" {
                    "Changed"
                } else {
                    "Invalid"
                },
                "first-head",
            )
        })?;
        let binding = verified.binding();
        if binding.epoch != startup.epoch
            || binding.writer_id != startup.writer
            || binding.claim.name != startup.claim.locator
            || binding.claim.sha256 != startup.claim.digest
            || binding.claim.etag != startup.claim.revision
            || verified.target().startup_attempt_nonce != startup.nonce
        {
            return Err(pending("Invalid", "claim"));
        }
        let mut next = startup.clone();
        next.first_head = Some(ReceiptRef {
            locator: binding.first_head.name.clone(),
            digest: binding.first_head.sha256.clone(),
            revision: binding.first_head.etag.clone(),
        });
        Ok(next)
    }
}

impl AdmissionPort for Adapter {
    fn first_head(
        &self,
        landed: &TransferLanded,
        startup: &StartupBinding,
    ) -> Result<StartupBinding, PortError> {
        let next = self.observe_first_head(startup)?;
        if landed.record() != &self.lifecycle {
            return Err(pending("Invalid", "lifecycle"));
        }
        Ok(next)
    }

    fn admitted(&self, startup: &StartupBinding) -> Result<ReceiptRef, PortError> {
        let (_, prefix) = self.sets.coordination();
        let first = startup
            .first_head
            .as_ref()
            .ok_or_else(|| pending("Invalid", "first-head"))?;
        if startup.claim.locator != image::coordination_name(&prefix, startup.epoch, "claim.json")
            || first.locator != first_head::first_head_name(&prefix, startup.epoch)
        {
            return Err(pending("Invalid", "locators"));
        }
        let observed = self.authority(startup)?;
        let record = &observed.record;
        let mut first_bytes = None;
        for reference in [&startup.claim, first] {
            let blob = self.read(&reference.locator)?;
            if cloud::sha_hex(&blob.bytes) != reference.digest || blob.etag != reference.revision {
                return Err(pending("Changed", &reference.locator));
            }
            if reference == first {
                first_bytes = Some(blob.bytes);
            }
        }
        let first_head =
            first_head::decode_first_head(first_bytes.as_deref().expect("first-head read above"))
                .map_err(|_| pending("Invalid", "first-head"))?;
        let name = admission_name(&prefix, startup.epoch);
        let blob = self.read(&name)?;
        let admission = decode(&blob.bytes).map_err(|_| pending("Invalid", &name))?;
        if admission.epoch != startup.epoch
            || admission.writer_id != startup.writer
            || admission.attempt_nonce != startup.nonce
            || admission.claim_receipt_sha256 != startup.claim.digest
            || admission.first_head_sha256 != first.digest
            || admission.installation_id != record.installation_id
            || admission.scope_id != record.scope_id
            || admission.lineage != record.lineage
            || admission.opened_head.epoch != startup.epoch
            || admission.opened_head.index_sha256.is_some()
            || admission.opened_head.sequence < first_head.head.sequence
        {
            return Err(pending("Invalid", &name));
        }
        Ok(ReceiptRef {
            locator: name,
            digest: cloud::sha_hex(&blob.bytes),
            revision: blob.etag,
        })
    }
}

#[cfg(test)]
#[path = "writer_admission_tests.rs"]
mod tests;
