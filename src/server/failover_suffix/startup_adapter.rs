//! DD-009 E7, packet S (S2 C): E5's startup port.
//!
//! [`StartupAdapter`] is E5's `StartupPort`. It resolves the successor's
//! canonical E+1 `claim.json` read-only and validates S2's full typed
//! receipt: writer, nonce, target, store, prefix and context, T's original
//! revision and base, and the current authority. It never restores, spawns,
//! re-claims or reconstructs a prepared image; a missing claim is Pending
//! or a definite fencing refusal, never a new attempt.
//!
//! Production construction belongs to I, after G's qualification (D9).
#![allow(dead_code)]

use std::{path::PathBuf, sync::Arc};

use super::{
    contract,
    driver::{PortError, StartupPort},
};
use crate::server::{
    authority::{self, AuthorityError, AuthorityStore, WriterProfile},
    cloud_backup::{self as cloud, StoreError},
    image_quarantine::{Context, Evidence, Unknown},
    tenant_provisioning::TransferLanded,
    writer_authority::image::{
        self, Receipt, history,
        membership::{self, Member, Membership},
    },
};

const MAX_CLAIM_BYTES: u64 = 64 * 1024;

fn pending(category: &str, subject: &str) -> PortError {
    PortError::Pending(contract::PendingReason {
        category: category.into(),
        subject: subject.into(),
    })
}

pub(in crate::server) trait ClaimHistory: Send + Sync {
    fn registered(&self, nonce: &str) -> Evidence<ClaimEvidence>;
}

/// What a [`ClaimHistory`] holds of one attempt's registration: exactly the
/// fields both readers source (S2's round 3 ruling). S compares them with
/// the claim receipt's attempt; the receipt's target stays identity-checked
/// by `same_store`, and the context carries the installation, scope and
/// lineage. Each reader has already validated `claim` against its own
/// record: C2c's `ClaimRequest::requests`, and `Membership::lookup`'s
/// contract (dd009-s2-membership.md section 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct ClaimEvidence {
    pub nonce: String,
    pub operation_id: String,
    pub epoch: u64,
    pub revision: String,
    pub etag: String,
    pub base: image::BaseRef,
    pub context: Context,
    pub claim: Option<history::ClaimRequest>,
}

impl ClaimEvidence {
    /// C2c's local registration, from the attempt's own volume.
    pub(super) fn local(registered: history::Registered) -> Self {
        let history::Registered {
            registration,
            claim,
        } = registered;
        let attempt = registration.attempt;
        Self {
            nonce: attempt.nonce,
            operation_id: registration.operation_id,
            epoch: attempt.epoch,
            revision: attempt.revision,
            etag: attempt.etag,
            base: attempt.base,
            context: registration.context,
            claim,
        }
    }

    /// Producer 1's linked member and its published claim request.
    pub(super) fn central(member: Member, claim: Option<membership::ClaimRequest>) -> Self {
        Self {
            nonce: member.nonce,
            operation_id: member.operation_id,
            epoch: member.epoch,
            revision: member.expected.revision,
            etag: member.expected.etag,
            base: member.expected.base,
            context: member.context,
            claim,
        }
    }
}

pub(super) struct LocalClaimHistory {
    history_epoch: PathBuf,
}

impl LocalClaimHistory {
    pub(super) fn new(history_epoch: PathBuf) -> Self {
        Self { history_epoch }
    }
}

impl ClaimHistory for LocalClaimHistory {
    fn registered(&self, nonce: &str) -> Evidence<ClaimEvidence> {
        history::read(&self.history_epoch)?
            .into_iter()
            .find(|entry| entry.registration.attempt.nonce == nonce)
            .map(ClaimEvidence::local)
            .ok_or(Unknown::Invalid("claim nonce"))
    }
}

/// Producer 1's central [`ClaimHistory`]: epoch E's attempt membership
/// ledger in the adapter's own trusted coordination store, read with
/// `Membership::lookup` (open or sealed; no seal needed). On ACA the suffix
/// runs on the control side, so it cannot read the successor's volume. A
/// nonce the ledger has not linked is `Missing`, which S answers as Pending,
/// or as the fence once the authority is past E (S-3).
pub(in crate::server) struct MembershipClaimHistory {
    sets: cloud::Sets,
    epoch: u64,
}

impl MembershipClaimHistory {
    /// `sets` must be the adapter's own trusted store sets; `epoch` is the
    /// epoch the attempts claim, T's E+1.
    pub(in crate::server) fn new(sets: cloud::Sets, epoch: u64) -> Self {
        Self { sets, epoch }
    }
}

impl ClaimHistory for MembershipClaimHistory {
    fn registered(&self, nonce: &str) -> Evidence<ClaimEvidence> {
        let (store, prefix) = self.sets.coordination();
        let membership = Membership::open(store.as_ref(), &prefix, self.epoch)
            .map_err(|_| Unknown::Invalid("attempt membership"))?;
        let (member, claim) = membership.lookup(nonce)?;
        Ok(ClaimEvidence::central(member, claim))
    }
}

fn same_store(attempt: &cloud::Target, target: &cloud::Target) -> bool {
    let cloud::Target {
        endpoint,
        account,
        container,
        coordination_container,
        prefix,
        auth: _,
        client_id: _,
    } = attempt;
    endpoint == &target.endpoint
        && account == &target.account
        && container == &target.container
        && coordination_container == &target.coordination_container
        && prefix == &target.prefix
}

/// E5's `StartupPort` for one suffix-owned transfer (packet S).
pub(in crate::server) struct StartupAdapter {
    sets: cloud::Sets,
    target: cloud::Target,
    authority_store_id: String,
    context: Context,
    history: Arc<dyn ClaimHistory>,
}

impl StartupAdapter {
    /// Inputs come from the trusted target/context resolver, never the claim
    /// or a CLI projection. `sets` must be connected to `target`; its store
    /// ID is independently bound by the invocation's accepted context.
    pub(in crate::server) fn new(
        sets: cloud::Sets,
        target: cloud::Target,
        authority_store_id: String,
        context: Context,
        history: Arc<dyn ClaimHistory>,
    ) -> Self {
        Self {
            sets,
            target,
            authority_store_id,
            context,
            history,
        }
    }

    fn read(&self, name: &str) -> Result<cloud::Blob, PortError> {
        let (store, _) = self.sets.coordination();
        let blob = store.get(name, MAX_CLAIM_BYTES).map_err(|error| {
            pending(
                match error {
                    StoreError::NotFound => "Missing",
                    StoreError::TooLarge => "Invalid",
                    _ => "Unreadable",
                },
                name,
            )
        })?;
        if blob.bytes.len() as u64 > MAX_CLAIM_BYTES
            || !(1..=256).contains(&blob.etag.len())
            || blob.etag.chars().any(char::is_control)
        {
            return Err(pending("Invalid", name));
        }
        Ok(blob)
    }

    fn authority(&self, receipt: &Receipt, landed: &TransferLanded) -> Result<(), PortError> {
        let (store, prefix) = self.sets.coordination();
        let observed = AuthorityStore::new(store, prefix).read().map_err(|error| {
            pending(
                match error {
                    AuthorityError::Missing => "Missing",
                    AuthorityError::Invalid => "Invalid",
                    _ => "Unreadable",
                },
                "authority",
            )
        })?;
        let record = &observed.record;
        let original = landed.record();
        if record.installation_id != original.installation_id
            || record.scope_id != original.scope_id
            || record.lineage != original.lineage
            || record.writer_profile != Some(WriterProfile::DisposableV1)
        {
            return Err(pending("Invalid", "authority context"));
        }
        if record.epoch > landed.epoch() {
            return Err(PortError::Refused(
                AuthorityError::Fenced {
                    observed_epoch: record.epoch,
                }
                .into(),
            ));
        }
        if record.epoch != receipt.claim_epoch
            || record.writer_id.as_deref() != Some(receipt.writer_id.as_str())
            || record.base != original.base
            || (record.phase == authority::Phase::Recovering
                && record.revision != receipt.claim_revision)
        {
            return Err(pending("Invalid", "claim authority"));
        }
        // A serving writer changes both revision and ETag as its head moves.
        // Neither the claim CAS's revision nor T's old ETag stays current.
        Ok(())
    }
}

impl StartupPort for StartupAdapter {
    /// S-3: once this lineage's authority is past E+1, nothing at E+1 can be
    /// admitted, so any Pending on the evidence path is the definite fence
    /// instead. An unreadable or foreign authority keeps the Pending.
    fn claim(&self, landed: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        match self.observe(landed) {
            Err(PortError::Pending(reason)) => {
                Err(self.fence(landed).unwrap_or(PortError::Pending(reason)))
            }
            other => other,
        }
    }
}

impl StartupAdapter {
    /// This lineage's authority past E+1, if observed: a definite fence.
    fn fence(&self, landed: &TransferLanded) -> Option<PortError> {
        let (store, prefix) = self.sets.coordination();
        let record = AuthorityStore::new(store, prefix).read().ok()?.record;
        let original = landed.record();
        (record.installation_id == original.installation_id
            && record.scope_id == original.scope_id
            && record.lineage == original.lineage
            && record.writer_profile == Some(WriterProfile::DisposableV1)
            && record.epoch > landed.epoch())
        .then(|| {
            PortError::Refused(
                AuthorityError::Fenced {
                    observed_epoch: record.epoch,
                }
                .into(),
            )
        })
    }

    fn observe(&self, landed: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        let original = landed.record();
        let (_, prefix) = self.sets.coordination();
        if self.target.validate().is_err()
            || super::super::store_id(&self.target).as_ref() != Ok(&self.authority_store_id)
            || prefix != self.target.prefix
            || self.context.store_prefix != prefix
            || self.context.incarnation != original.installation_id
            || self.context.scope != original.scope_id
            || self.context.lineage != original.lineage
            || self.context.writer_profile != "disposable-v1"
            || self.context.measurement.is_none()
            || original.validate().is_err()
            || original.epoch != landed.epoch()
            || original.writer_profile != Some(WriterProfile::DisposableV1)
            || original.writer_id.is_some()
            || original.phase != authority::Phase::Recovering
            || landed.headless()
        {
            return Err(pending("Invalid", "startup context"));
        }
        let base = original
            .base
            .as_ref()
            .ok_or_else(|| pending("Invalid", "T base"))?;
        let name = image::coordination_name(&prefix, landed.epoch(), image::CLAIM_FILE);
        let blob = self.read(&name)?;
        let receipt =
            image::decode_claim_receipt(&blob.bytes).map_err(|_| pending("Invalid", &name))?;
        if serde_json::to_vec(&receipt).map_err(|_| pending("Invalid", &name))? != blob.bytes {
            return Err(pending("Invalid", &name));
        }
        let attempt = &receipt.attempt;
        if receipt.claim_epoch != landed.epoch()
            || attempt.epoch != landed.epoch()
            || attempt.installation_id != original.installation_id
            || attempt.scope_id != original.scope_id
            || attempt.lineage != original.lineage
            || !same_store(&attempt.target, &self.target)
            || attempt.revision != original.revision
            || attempt.base
                != (image::BaseRef {
                    set_id: base.set_id.clone(),
                    epoch: base.epoch,
                    sequence: base.sequence,
                    manifest_sha256: base.manifest_sha256.clone(),
                })
        {
            return Err(pending("Invalid", "claim binding"));
        }
        let registered = self.history.registered(&attempt.nonce).map_err(|error| {
            let (category, subject) = match error {
                Unknown::Missing(subject) => ("Missing", subject),
                Unknown::Unreadable(subject) => ("Unreadable", subject),
                Unknown::Invalid(subject) => ("Invalid", subject),
                Unknown::Changed => ("Changed", "attempt history"),
                Unknown::Persistence => ("Persistence", "attempt history"),
                Unknown::Capacity => ("Capacity", "attempt history"),
            };
            pending(category, subject)
        })?;
        if registered.nonce != attempt.nonce
            || registered.operation_id.strip_prefix("start-") != Some(attempt.nonce.as_str())
            || registered.epoch != attempt.epoch
            || registered.revision != attempt.revision
            || registered.etag != attempt.etag
            || registered.base != attempt.base
            || registered.context != self.context
        {
            return Err(pending("Invalid", "claim history"));
        }
        if registered.claim.is_none() {
            return Err(pending("Missing", "claim request"));
        }
        self.authority(&receipt, landed)?;
        let readback = self.read(&name)?;
        if readback.bytes != blob.bytes || readback.etag != blob.etag {
            return Err(pending("Changed", &name));
        }
        self.authority(&receipt, landed)?;
        Ok(contract::StartupBinding {
            claim: contract::ReceiptRef {
                locator: name,
                digest: cloud::sha_hex(&blob.bytes),
                revision: blob.etag,
            },
            epoch: receipt.claim_epoch,
            writer: receipt.writer_id,
            nonce: attempt.nonce.clone(),
            first_head: None,
        })
    }
}

#[cfg(test)]
#[path = "startup_adapter_tests.rs"]
mod tests;
