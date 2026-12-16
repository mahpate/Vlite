//! A request closes mutation checks, but proves nothing to readers. Only the
//! drained source writer can seal its verified full baseline. The seal stays
//! on the authority through claim and replacement baseline verification.

use super::{
    AuthorityError, AuthorityStore, Claim, HeadRef, Maintenance, MaintenanceOutcome,
    MaintenanceState, Observed, Phase, Record,
};
use crate::server::cloud_backup::{is_sha256, lower_hex};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SealedCut {
    pub operation_id: String,
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub writer_id: String,
    pub revision: String,
    pub head: HeadRef,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server) enum Planned {
    Requested {
        operation_id: String,
    },
    Sealed {
        cut: Box<SealedCut>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "present"
        )]
        successor_sha256: Option<String>,
    },
}

pub(super) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

impl Planned {
    pub fn operation_id(&self) -> &str {
        match self {
            Self::Requested { operation_id } => operation_id,
            Self::Sealed { cut, .. } => &cut.operation_id,
        }
    }

    #[allow(clippy::result_large_err)]
    pub(super) fn validate(&self, record: &Record) -> Result<(), AuthorityError> {
        let id = |s: &str| s.len() == 32 && lower_hex(s.as_bytes());
        if record.writer_profile.is_some() || !id(self.operation_id()) {
            return Err(AuthorityError::Invalid);
        }
        let Self::Sealed {
            cut,
            successor_sha256,
        } = self
        else {
            return if record.phase == Phase::Serving {
                Ok(())
            } else {
                Err(AuthorityError::Invalid)
            };
        };
        if !id(&cut.writer_id)
            || !id(&cut.revision)
            || cut.bytes == 0
            || cut.installation_id != record.installation_id
            || cut.scope_id != record.scope_id
            || cut.lineage != record.lineage
            || cut.head.index_sha256.is_some()
            || cut.head.epoch.checked_add(1) != Some(record.epoch)
            || record.base.as_ref() != Some(&cut.head)
        {
            return Err(AuthorityError::Invalid);
        }
        match (&record.maintenance, &record.writer_id, successor_sha256) {
            (Some(m), None, None)
                if m.operation_id == cut.operation_id
                    && m.sequence.is_none_or(|s| s == cut.head.sequence)
                    && (m.outcome != Some(MaintenanceOutcome::Original)
                        || m.database_sha256.as_ref() == Some(&cut.head.chain_sha256)) =>
            {
                Ok(())
            }
            (None, Some(writer), Some(sha))
                if writer != &cut.writer_id
                    && is_sha256(sha)
                    && record.head.as_ref().is_none_or(|h| {
                        h.index_sha256.is_none()
                            && h.sequence == cut.head.sequence
                            && h.set_id != cut.head.set_id
                            && h.chain_sha256 == *sha
                    }) =>
            {
                Ok(())
            }
            _ => Err(AuthorityError::Invalid),
        }
    }
}

impl Record {
    pub fn sealed_cut(&self) -> Option<&SealedCut> {
        match self.planned.as_deref()? {
            Planned::Sealed { cut, .. } => Some(cut),
            Planned::Requested { .. } => None,
        }
    }
}

#[allow(clippy::result_large_err)]
impl AuthorityStore {
    pub fn request_cut(
        &self,
        current: &Observed,
        operation_id: &str,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if current.record.planned.is_some()
            || current.record.phase != Phase::Serving
            || current.record.writer_profile.is_some()
        {
            return Err(AuthorityError::Invalid);
        }
        let mut record = current.record.clone();
        record.planned = Some(Box::new(Planned::Requested {
            operation_id: operation_id.into(),
        }));
        record.revision = Self::fresh_id()?;
        self.put_maintenance(current, record)
    }

    pub fn cancel_cut(&self, current: &Observed, op: &str) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if !matches!(current.record.planned.as_deref(), Some(Planned::Requested { operation_id }) if operation_id == op)
        {
            return Err(AuthorityError::Invalid);
        }
        self.clear_plan(current)
    }

    /// An unconfirmed request may still land. Retire its ETag and also
    /// invalidate a retry that already loaded the old journal revision.
    pub fn cancel_unconfirmed_cut(
        &self,
        current: &Observed,
        revision: &str,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if current.record.revision != revision
            || current.record.planned.is_some()
            || current.record.phase != Phase::Serving
            || current.record.writer_profile.is_some()
        {
            return Err(AuthorityError::Invalid);
        }
        self.clear_plan(current)
    }

    pub fn seal_cut(
        &self,
        current: &Observed,
        claim: &Claim,
        op: &str,
        digest: &str,
        bytes: u64,
        sequence: u64,
    ) -> Result<Observed, AuthorityError> {
        let record = &current.record;
        record.validate()?;
        Self::check_writer(claim, current)?;
        let head = record.head.as_ref().ok_or(AuthorityError::Invalid)?;
        if !matches!(record.planned.as_deref(), Some(Planned::Requested { operation_id }) if operation_id == op)
            || head.index_sha256.is_some()
            || digest != head.chain_sha256
            || head.sequence != sequence
            || bytes == 0
        {
            return Err(AuthorityError::Invalid);
        }
        let cut = SealedCut {
            operation_id: op.into(),
            installation_id: record.installation_id.clone(),
            scope_id: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            writer_id: claim.writer_id.clone(),
            revision: record.revision.clone(),
            head: head.clone(),
            bytes,
        };
        self.freeze_with_plan(
            current,
            op,
            Some(Box::new(Planned::Sealed {
                cut: Box::new(cut),
                successor_sha256: None,
            })),
        )
    }

    /// The stopped claimant's installed image has been authenticated under
    /// exclusion. Never replace a writer within an already published epoch.
    pub fn recover_cut_claim(
        &self,
        current: &Observed,
        op: &str,
        digest: &str,
        outcome: MaintenanceOutcome,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        let mut record = current.record.clone();
        let Some(Planned::Sealed {
            cut,
            successor_sha256,
        }) = record.planned.as_deref_mut()
        else {
            return Err(AuthorityError::Invalid);
        };
        if cut.operation_id != op || successor_sha256.as_deref() != Some(digest) {
            return Err(AuthorityError::Invalid);
        }
        if let Some(verified) = record.head.take() {
            // A reader may already have adopted this claimant's identity.
            // Fence it by transferring from the independently restored head.
            record.epoch = record.epoch.checked_add(1).ok_or(AuthorityError::Invalid)?;
            record.base = Some(verified);
            record.phase = Phase::Recovering;
            record.planned = None;
        } else {
            *successor_sha256 = None;
            record.maintenance = Some(Maintenance {
                operation_id: op.into(),
                state: MaintenanceState::Ready,
                sequence: Some(cut.head.sequence),
                database_sha256: Some(digest.into()),
                outcome: Some(outcome),
            });
        }
        record.writer_id = None;
        record.claimed_unix_ms = None;
        record.revision = Self::fresh_id()?;
        self.put_maintenance(current, record)
    }

    pub fn retire_cut(
        &self,
        current: &Observed,
        claim: &Claim,
        digest: &str,
        sequence: u64,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        Self::check_writer(claim, current)?;
        let head = current
            .record
            .head
            .as_ref()
            .ok_or(AuthorityError::Invalid)?;
        if current.record.sealed_cut().is_none()
            || head.sequence != sequence
            || head.chain_sha256 != digest
        {
            return Err(AuthorityError::Invalid);
        }
        self.clear_plan(current)
    }

    fn clear_plan(&self, current: &Observed) -> Result<Observed, AuthorityError> {
        let mut record = current.record.clone();
        record.planned = None;
        record.revision = Self::fresh_id()?;
        self.put_maintenance(current, record)
    }
}
