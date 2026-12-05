//! DD-009 E7 lane I (item 8, PC): V's custody over a claimed invocation,
//! reached through `ClaimedInvocation::suffix_custody`.

use super::{
    Operations, Payload, transfer,
    trusted_invocation::{ClaimedInvocation, NoReadersCampaign, SuffixCustody},
};
use crate::server::{
    cloud_backup as cloud,
    control_state::{OperationKind, Slot},
    failover::api::DecimalU64,
    failover::operations::phase_two::{
        lifecycle::suffix::contract,
        reservation_context::{SuffixReservation, resolve_suffix_reservation},
    },
    image_quarantine::{
        AttemptKey, Context, Evidence, Lifecycle, Nonce, ReaderRequirement, Unknown,
        records::RecordOwnership,
    },
    reader_apply::closure::{self, ClosureKind},
    writer_authority::image::{
        self,
        membership::{Membership, MembershipOwnership, Seal},
    },
    writer_fence::first_head,
};
use std::sync::{Arc, Mutex};

/// V's custody of one claimed invocation, for the startup `observed` this run.
pub(in crate::server) fn held_custody(
    claimed: &ClaimedInvocation,
    observed: contract::StartupBinding,
) -> Arc<dyn SuffixCustody> {
    Arc::new(Custody {
        shared: claimed.no_readers_campaign(),
        observed,
        returned: Mutex::new(Vec::new()),
    })
}

struct Custody {
    // This owned view retains the invocation's original Arc<TrustedInvocation>
    // and Arc<Held> without copying either linear grant.
    shared: NoReadersCampaign,
    observed: contract::StartupBinding,
    returned: Mutex<Vec<Lifecycle>>,
}

impl Custody {
    fn live(&self) -> Evidence<SuffixReservation> {
        let held = self.shared.held();
        let pair = self.shared.invocation().operations();
        let root = pair
            .scope()
            .prefix
            .strip_suffix('/')
            .ok_or(Unknown::Invalid("operations root"))?;
        let ops = Operations::new(pair.store().clone(), root);
        ops.suffix_holds(held.owned())
            .map_err(|_| Unknown::Changed)?;
        let (snapshot, _) = held
            .objects()
            .read()
            .map_err(|_| Unknown::Unreadable("tenant slot"))?;
        let entry = snapshot
            .lifecycle(&held.intent().tenant_id)
            .ok_or(Unknown::Changed)?;
        let Slot::Reserved {
            operation_id,
            kind: OperationKind::Transfer,
            request_digest,
            cancellation_requested: false,
            ..
        } = &entry.slot
        else {
            return Err(Unknown::Changed);
        };
        if operation_id != &held.intent().operation_id
            || request_digest != &held.intent().request_digest
            || DecimalU64::from(entry.generation) != held.landed().lifecycle_generation()
        {
            return Err(Unknown::Changed);
        }
        let Payload::Transfer { target, .. } = &held.intent().payload else {
            return Err(Unknown::Invalid("held transfer"));
        };
        resolve_suffix_reservation(
            transfer::journal(&ops),
            held.landed().phase_two_id(),
            target,
            held.landed().receipt(),
        )
        .map_err(|_| Unknown::Changed)
    }

    fn successor(&self, measurement_profile: &str) -> Evidence<(Context, AttemptKey, String)> {
        let invocation = self.shared.invocation();
        let pair = invocation.authority();
        let store = pair.store().as_ref();
        let prefix = &pair.scope().prefix;
        let epoch = self.shared.held().landed().epoch();
        let claim_name = image::coordination_name(prefix, epoch, image::CLAIM_FILE);
        let claim_blob = store
            .get(&claim_name, 64 * 1024)
            .map_err(|_| Unknown::Unreadable("successor claim"))?;
        let claim = image::decode_claim_receipt(&claim_blob.bytes)
            .map_err(|_| Unknown::Invalid("successor claim"))?;
        let claim_ref = reference(claim_name, &claim_blob);
        let head_name = first_head::first_head_name(prefix, epoch);
        let head_blob = store
            .get(&head_name, first_head::MAX_FIRST_HEAD_BYTES)
            .map_err(|_| Unknown::Unreadable("successor first head"))?;
        let head = first_head::decode_first_head(&head_blob.bytes)
            .map_err(|_| Unknown::Invalid("successor first head"))?;
        if self.observed.claim != claim_ref
            || self.observed.first_head != Some(reference(head_name, &head_blob))
            || self.observed.epoch != epoch
            || claim.claim_epoch != epoch
            || claim.attempt.epoch != epoch
            || self.observed.writer != claim.writer_id
            || self.observed.nonce != claim.attempt.nonce
            || head.epoch != epoch
            || head.writer_id != claim.writer_id
            || head.attempt_nonce != claim.attempt.nonce
            || head.claim_receipt_sha256 != claim_ref.digest
        {
            return Err(Unknown::Changed);
        }
        // The identity names only the measurement ID. The registered successor
        // supplies its capacity digest; never invent one from that ID.
        let (member, _) = Membership::open(store, prefix, epoch)
            .map_err(|_| Unknown::Invalid("successor membership"))?
            .lookup(&claim.attempt.nonce)?;
        let scope = &invocation.binding().scope;
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: scope.installation_id.clone(),
            scope: scope.scope_id.clone(),
            lineage: scope.lineage.clone(),
            store_prefix: prefix.clone(),
            measurement: member.context.measurement.clone(),
        };
        if member.context != context
            || context
                .measurement
                .as_ref()
                .is_none_or(|m| m.measurement_profile_id != measurement_profile)
            || claim.attempt.installation_id != context.incarnation
            || claim.attempt.scope_id != context.scope
            || claim.attempt.lineage != context.lineage
        {
            return Err(Unknown::Invalid("successor context"));
        }
        let nonce = &claim.attempt.nonce;
        let bytes = (0..nonce.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&nonce[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Unknown::Invalid("successor nonce"))?;
        let successor = AttemptKey {
            context: context.clone(),
            epoch,
            writer: claim.writer_id,
            nonce: Nonce::from_bytes(&bytes)?,
        };
        Ok((context, successor, head.head.set_id))
    }
}

fn reference(locator: String, blob: &cloud::Blob) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator,
        digest: cloud::sha_hex(&blob.bytes),
        revision: blob.etag.clone(),
    }
}

fn reader_requirement(kind: &ClosureKind, digest: &str) -> ReaderRequirement {
    match kind {
        ClosureKind::Handoff => ReaderRequirement::Handoff(digest.into()),
        ClosureKind::NoReadersRequired(_) => ReaderRequirement::NoReadersRequired(digest.into()),
    }
}

impl SuffixCustody for Custody {
    fn expected_lifecycle(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Evidence<Lifecycle> {
        let reservation = self.live()?;
        let owned = self.shared.held().owned();
        if identity.operation_id != owned.operation_id()
            || identity.lifecycle_generation != owned.lifecycle_generation()
            || identity.attempt != owned.attempt()
            || identity.fence != owned.fence_generation()
            || identity.transfer_receipt != owned.transfer_receipt()
            || identity.reservation_id != reservation.reservation_id()
            || identity.reservation_generation != reservation.generation()
        {
            return Err(Unknown::Changed);
        }
        let (context, successor, successor_head) = self.successor(&identity.measurement_profile)?;
        let lifecycle = Lifecycle {
            context,
            operation: owned.operation_id().into(),
            generation: owned.lifecycle_generation(),
            owner: owned.attempt().into(),
            fence: owned.fence_generation(),
            reservation: reservation.reservation_id().into(),
            reservation_generation: reservation.generation(),
            transfer_digest: owned.transfer_receipt().into(),
            successor,
            successor_head,
            reader: reader_requirement(readers.kind(), readers.digest()),
            round: round.round.clone(),
        };
        self.returned
            .lock()
            .map_err(|_| Unknown::Persistence)?
            .push(lifecycle.clone());
        Ok(lifecycle)
    }
}

impl RecordOwnership for Custody {
    fn check(&self, lifecycle: &Lifecycle) -> Evidence<()> {
        if !self
            .returned
            .lock()
            .map_err(|_| Unknown::Persistence)?
            .contains(lifecycle)
        {
            return Err(Unknown::Changed);
        }
        self.live()?;
        Ok(())
    }
}

impl MembershipOwnership for Custody {
    fn check(&self, seal: &Seal) -> Evidence<()> {
        let held = self.shared.held();
        let owned = held.owned();
        if seal.operation_id != owned.operation_id()
            || seal.lifecycle_generation != owned.lifecycle_generation()
            || seal.fence != owned.fence_generation()
            || seal.transfer_digest != owned.transfer_receipt()
            || seal.successor_epoch != held.landed().epoch()
        {
            return Err(Unknown::Changed);
        }
        self.live()?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "suffix_custody_tests.rs"]
mod tests;
