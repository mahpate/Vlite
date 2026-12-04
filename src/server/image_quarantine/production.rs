//! Sealed retired-epoch membership and honest inaccessible-member Pending.
//! Membership is not process closure; producer 4 remains unsupported.
#![allow(dead_code)]

use super::*;
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::{
        contract,
        driver::{ClassificationPort, PortError, VolumeOutcome},
    },
    reader_apply::closure,
    tenant_provisioning::trusted_invocation::SuffixCustody,
    writer_authority::image::{
        history::Process,
        membership::{Membership, MembershipOwnership, Seal, SealedRoster},
    },
};

fn mapped_roster(sealed: &SealedRoster, context: &Context) -> Evidence<Roster> {
    let mut registered = Vec::new();
    for member in &sealed.members {
        if member.context != *context || member.epoch != sealed.epoch {
            return Err(Unknown::Invalid("sealed member context or epoch"));
        }
        let nonce = &member.nonce;
        if nonce.len() != 32
            || !nonce
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(Unknown::Invalid("sealed member nonce"));
        }
        let bytes: Vec<_> = (0..32)
            .step_by(2)
            .map(|i| u8::from_str_radix(&nonce[i..i + 2], 16))
            .collect::<Result<_, _>>()
            .map_err(|_| Unknown::Invalid("sealed member nonce"))?;
        let process_start = match &member.process {
            Process::Linux {
                pid,
                start_ticks,
                boot_id,
            } => format!("{boot_id}:{pid}:{start_ticks}"),
            Process::Unavailable => "unavailable".into(),
        };
        registered.push(RegisteredAttempt {
            schema: 2,
            key: ProvisionalKey {
                context: member.context.clone(),
                epoch: member.epoch,
                nonce: Nonce::from_bytes(&bytes)?,
                root: RootLocator {
                    replica: member
                        .replica
                        .clone()
                        .unwrap_or_else(|| "unavailable".into()),
                    process_start,
                    private_volume: member.volume.clone(),
                    generated_child: member.child.clone(),
                },
            },
            operation: member.operation_id.clone(),
            intent_digest: records::hex(&Sha256::digest(
                serde_json::to_vec(member).map_err(|_| Unknown::Persistence)?,
            )),
            evidence: AttemptEvidence::ClaimOutcomeUnknown,
            stage: Stage::Registered,
            no_resume: false,
            effects_settled: Err(Unknown::Missing("member work settlement")),
            set_ids: Vec::new(),
            objects_digest: Err(Unknown::Missing("member work objects")),
            tombstone_revision: Err(Unknown::Missing("member tombstone")),
            late_upload: false,
        });
    }
    Ok(Roster {
        schema: 2,
        operation: sealed.seal.operation_id.clone(),
        sealed: true,
        // The chain's dense member count is a real counter, not a parsed
        // or hashed native ETag. VolumeRoundRef retains that ETag verbatim.
        revision: sealed.members.len() as u64,
        attempts: Vec::new(),
        registered,
        observations: Vec::new(),
        complete: true,
    })
}

fn mapped_rounds(sealed: &SealedRoster) -> Evidence<Vec<contract::VolumeRoundRef>> {
    if sealed.members.is_empty() {
        return Err(Unknown::Missing(
            "retired epoch has no linked members (producer 1)",
        ));
    }
    let mut volumes = std::collections::BTreeSet::new();
    let mut rounds = Vec::new();
    for member in &sealed.members {
        if member.volume.is_empty() {
            return Err(Unknown::Invalid("sealed member volume"));
        }
        if volumes.insert(&member.volume) {
            let round = records::hex(&Sha256::digest(
                serde_json::to_vec(&(
                    sealed.epoch,
                    &sealed.seal.operation_id,
                    &sealed.inventory,
                    &member.volume,
                ))
                .map_err(|_| Unknown::Persistence)?,
            ));
            rounds.push(contract::VolumeRoundRef {
                volume: member.volume.clone(),
                round,
                roster_revision: sealed.revision.clone(),
                inventory_revision: sealed.inventory.clone(),
                dependencies: Vec::new(),
            });
        }
    }
    Ok(rounds)
}

struct SealOwnership<'a> {
    custody: &'a dyn SuffixCustody,
    lifecycle: &'a Lifecycle,
    seal: Seal,
}

impl MembershipOwnership for SealOwnership<'_> {
    fn check(&self, seal: &Seal) -> Evidence<()> {
        self.custody.check(self.lifecycle)?;
        if *seal != self.seal
            || seal.operation_id != self.lifecycle.operation
            || seal.lifecycle_generation != self.lifecycle.generation
            || seal.fence != self.lifecycle.fence
            || seal.transfer_digest != self.lifecycle.transfer_digest
            || seal.successor_epoch != self.lifecycle.successor.epoch
        {
            return Err(Unknown::Changed);
        }
        Ok(())
    }
}

fn committed<S: crate::server::cloud_backup::ObjectStore + ?Sized, O: SuffixCustody + ?Sized>(
    receipt: &QuarantineReceipt,
    store: &records::ObjectRecordStore<'_, S, O>,
    lifecycle: &Lifecycle,
    boundary: &impl AuthorityView,
) -> VolumeOutcome {
    let expected = receipt.record();
    match store.read_exact(
        expected.digest,
        lifecycle,
        &expected.classification.dependencies,
        boundary,
    ) {
        Ok(record) if record == *expected => VolumeOutcome::Committed(contract::ReceiptRef {
            locator: store.locator(),
            digest: records::hex(&record.digest),
            revision: record.revision.to_string(),
        }),
        Ok(_) => VolumeOutcome::Pending(vec![pending(Unknown::Changed, "V: committed round")]),
        Err(reason) => VolumeOutcome::Pending(vec![pending(reason, "V: committed round")]),
    }
}

fn pending(reason: Unknown, subject: &str) -> contract::PendingReason {
    let (category, detail) = match reason {
        Unknown::Missing(detail) => ("Missing", detail),
        Unknown::Unreadable(detail) => ("Unreadable", detail),
        Unknown::Invalid(detail) => ("Invalid", detail),
        Unknown::Changed => ("Changed", "round boundary changed"),
        Unknown::Persistence => (
            "Persistence",
            "indexed classification could not be resolved",
        ),
        Unknown::Capacity => ("Capacity", "capacity evidence could not be resolved"),
    };
    contract::PendingReason {
        category: category.into(),
        subject: format!("{subject}: {detail}"),
    }
}

/// E5's `ClassificationPort` for one suffix-owned transfer (packet V).
pub(in crate::server) struct ClassificationAdapter {
    inputs: Option<ClassificationInputs>,
}

/// Item 8 opens E's membership over its connected authority pair.
pub(in crate::server) trait MembershipSource: Send + Sync {
    fn membership(&self) -> Evidence<Membership<'_>>;
}

struct ClassificationInputs {
    membership: std::sync::Arc<dyn MembershipSource>,
    custody: std::sync::Arc<dyn SuffixCustody>,
    lifecycle: Lifecycle,
    sealed_unix_ms: u64,
}

impl ClassificationAdapter {
    pub(in crate::server) fn unwired() -> Self {
        Self { inputs: None }
    }

    /// Item 8 supplies the connected membership and custody, and the exact
    /// lifecycle already obtained from that custody in this invocation.
    pub(in crate::server) fn new(
        membership: std::sync::Arc<dyn MembershipSource>,
        custody: std::sync::Arc<dyn SuffixCustody>,
        lifecycle: Lifecycle,
        sealed_unix_ms: u64,
    ) -> Self {
        Self {
            inputs: Some(ClassificationInputs {
                membership,
                custody,
                lifecycle,
                sealed_unix_ms,
            }),
        }
    }

    fn sealed(&self, identity: &contract::SuffixIdentity) -> Evidence<SealedRoster> {
        let inputs = self.inputs.as_ref().ok_or(Unknown::Missing(
            "E's membership is not sealed (producer 1)",
        ))?;
        let lifecycle = &inputs.lifecycle;
        let membership = inputs.membership.membership()?;
        inputs.custody.check(lifecycle)?;
        if identity.operation_id != lifecycle.operation
            || identity.lifecycle_generation != lifecycle.generation
            || identity.fence != lifecycle.fence
            || identity.reservation_id != lifecycle.reservation
            || identity.reservation_generation != lifecycle.reservation_generation
            || identity.transfer_receipt != lifecycle.transfer_digest
            || membership.epoch().checked_add(1) != Some(lifecycle.successor.epoch)
        {
            return Err(Unknown::Changed);
        }
        let seal = Seal {
            operation_id: lifecycle.operation.clone(),
            lifecycle_generation: lifecycle.generation,
            fence: lifecycle.fence,
            transfer_digest: lifecycle.transfer_digest.clone(),
            successor_epoch: lifecycle.successor.epoch,
            sealed_unix_ms: inputs.sealed_unix_ms,
        };
        let ownership = SealOwnership {
            custody: inputs.custody.as_ref(),
            lifecycle,
            seal: seal.clone(),
        };
        ownership.check(&seal)?;
        membership.seal(seal, &ownership)?;
        let roster = membership.sealed()?;
        if roster.epoch != membership.epoch()
            || roster.seal.operation_id != lifecycle.operation
            || roster.seal.transfer_digest != lifecycle.transfer_digest
            || roster.seal.successor_epoch != lifecycle.successor.epoch
            || roster.seal.fence > lifecycle.fence
            || roster.seal.lifecycle_generation > lifecycle.generation
        {
            return Err(Unknown::Changed);
        }
        inputs.custody.check(lifecycle)?;
        Ok(roster)
    }
}

impl ClassificationPort for ClassificationAdapter {
    fn rounds(
        &self,
        identity: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        self.sealed(identity)
            .and_then(|roster| mapped_rounds(&roster))
            .map_err(|reason| {
                PortError::Pending(pending(
                    reason,
                    "V: E's membership is not sealed (producer 1)",
                ))
            })
    }

    fn assess(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        let sealed = self.sealed(identity).map_err(|reason| {
            PortError::Pending(pending(
                reason,
                "V: E's membership is not sealed (producer 1)",
            ))
        })?;
        let inputs = self.inputs.as_ref().ok_or_else(|| {
            PortError::Pending(pending(Unknown::Missing("suffix custody"), "V: producer 1"))
        })?;
        let check = || -> Evidence<()> {
            if !mapped_rounds(&sealed)?.contains(round) {
                return Err(Unknown::Changed);
            }
            let lifecycle = inputs
                .custody
                .expected_lifecycle(identity, round, readers)?;
            let mut expected = inputs.lifecycle.clone();
            expected.round.clone_from(&round.round);
            if lifecycle != expected {
                return Err(Unknown::Changed);
            }
            inputs.custody.check(&lifecycle)?;
            let roster = mapped_roster(&sealed, &lifecycle.context)?;
            match inventory::validate(&roster, &lifecycle.context, &lifecycle.operation) {
                Ok(()) | Err(Unknown::Missing("exact root observation")) => Ok(()),
                Err(reason) => Err(reason),
            }
        };
        if let Err(reason) = check() {
            return Ok(VolumeOutcome::Pending(vec![pending(
                reason,
                "V: round custody or inventory",
            )]));
        }
        Ok(inaccessible_members(&sealed, &round.volume))
    }
}

fn inaccessible_members(sealed: &SealedRoster, volume: &str) -> VolumeOutcome {
    let reasons: Vec<_> = sealed
        .members
        .iter()
        .filter(|m| m.volume == volume)
        .map(|member| {
            pending(
                Unknown::Missing("exact root observation"),
                &format!(
                    "V: no exact root observation for member {} on {} (producer 4)",
                    member.nonce, member.volume
                ),
            )
        })
        .collect();
    if reasons.is_empty() {
        return VolumeOutcome::Pending(vec![pending(
            Unknown::Changed,
            "V: volume not in sealed membership",
        )]);
    }
    VolumeOutcome::Pending(reasons)
}

/// S6's production views for one round (packet V).
pub(super) struct RoundSources<'a> {
    membership: Option<&'a Membership<'a>>,
    context: Option<&'a Context>,
}

impl<'a> RoundSources<'a> {
    pub(super) fn unwired() -> Self {
        Self {
            membership: None,
            context: None,
        }
    }

    pub(super) fn new(membership: &'a Membership<'a>, context: &'a Context) -> Self {
        Self {
            membership: Some(membership),
            context: Some(context),
        }
    }
}

impl AttemptInventory for RoundSources<'_> {
    fn roster(&self) -> Evidence<Roster> {
        let membership = self.membership.ok_or(Unknown::Missing(
            "E's membership is not sealed (producer 1)",
        ))?;
        let context = self.context.ok_or(Unknown::Missing("round context"))?;
        mapped_roster(&membership.sealed()?, context)
    }
}

impl AuthorityView for RoundSources<'_> {
    fn authority(&self) -> Evidence<Authority> {
        Err(Unknown::Missing("current successor authority and base"))
    }

    fn dependencies(&self) -> Evidence<Dependencies> {
        Err(Unknown::Missing(
            "current full lifecycle and durable dependency counters",
        ))
    }
}

impl ProtectionView for RoundSources<'_> {
    fn protections(&self) -> Evidence<Vec<Protection>> {
        Err(Unknown::Missing(
            "complete native head, base and protection object tuples",
        ))
    }
}

impl ProcessWitness for RoundSources<'_> {
    fn owner(&self, _: &AttemptKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing(
            "qualified exact process and volume lifetime witness",
        ))
    }

    fn provisional_owner(&self, _: &ProvisionalKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing(
            "qualified provisional process and volume lifetime witness",
        ))
    }
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
