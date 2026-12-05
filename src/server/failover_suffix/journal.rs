//! DD-009 slice E: the transfer suffix's part of the operation journal.
//! The file sits with the suffix's other files (`failover_suffix.rs`), but
//! the module is a child of `tenant_provisioning`, so its methods reuse the
//! journal's private compare-and-swap, fence and high-water helpers rather
//! than a second owner store (ruling D1; design report 8e76c355, 2.1).
//!
//! Generic ownership never admits these grants. This journal fences its
//! own writes only; the driver must separately fence each external effect.
use super::*;
use crate::server::failover::operations::phase_two::lifecycle::suffix::{
    ResolvedSuffixCompletion, contract,
};

/// A transfer suffix's state in its operation journal (`Journal::suffix`):
/// the landed T it was claimed from. Its presence puts the operation in
/// suffix-only mode for good. Its schema is
/// `vlite.tenant-deployment.transfer-suffix.v1`. E1 may add fields, each
/// optional, so that a state written with only these four still reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixState {
    pub(super) schema: String,
    /// The transfer's phase-two operation: its sealed `TransferPrepared`
    /// record is T.
    pub(super) phase_two_id: String,
    /// The lifecycle generation the transfer's target binds (L).
    pub(super) lifecycle_generation: u64,
    /// The transfer receipt: the SHA-256 of T's exact sealed bytes
    /// (`TransferLanded::receipt`), not phase two's terminal digest.
    pub(super) transfer_receipt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) events: Option<Vec<contract::EventRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) completion_digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct SuffixPredecessor {
    operation_id: String,
    attempt: Option<String>,
    fence: u64,
    generation: u64,
}

impl SuffixPredecessor {
    /// The journal's fence when it was read: the next suffix claim takes
    /// this plus one (`transfer-stage`, item 0 amendment 3 P3).
    pub(in crate::server) fn fence(&self) -> u64 {
        self.fence
    }
}

#[derive(Debug)]
pub(in crate::server) struct SuffixOwned {
    operation_id: String,
    fence: Fence,
    state: SuffixState,
    cancellation_requested: bool,
    intent: Intent,
}

impl SuffixOwned {
    pub(in crate::server) fn operation_id(&self) -> &str {
        &self.operation_id
    }
    pub(in crate::server) fn attempt(&self) -> &str {
        &self.fence.attempt
    }
    pub(in crate::server) fn fence_generation(&self) -> u64 {
        self.fence.epoch
    }
    pub(in crate::server) fn lifecycle_generation(&self) -> u64 {
        self.state.lifecycle_generation
    }
    pub(in crate::server) fn transfer_receipt(&self) -> &str {
        &self.state.transfer_receipt
    }
    pub(in crate::server) fn cancellation_requested(&self) -> bool {
        self.cancellation_requested
    }

    pub(in crate::server) fn identity(
        &self,
        landed: &TransferLanded,
        context: &crate::server::failover::operations::phase_two::lifecycle::suffix::driver::IdentityContext,
    ) -> Result<contract::SuffixIdentity, ApiError> {
        if landed.operation_id() != self.operation_id()
            || landed.lifecycle_generation() != DecimalU64::from(self.lifecycle_generation())
            || landed.receipt() != self.transfer_receipt()
        {
            return Err(invalid("suffix landed transfer does not match its owner"));
        }
        let Payload::Transfer { target, .. } = &self.intent.payload else {
            return Err(state_invalid());
        };
        let identity = contract::SuffixIdentity {
            tenant: self.intent.tenant_id.clone(),
            operation_id: self.operation_id().to_owned(),
            phase_two_id: self.state.phase_two_id.clone(),
            request_digest: self.intent.request_digest.clone(),
            target_digest: sha256_hex(&serde_json::to_vec(target).map_err(|_| state_invalid())?),
            authority_store_id: target.authority_store_id.clone(),
            authority_prefix: target.authority_prefix.clone(),
            lifecycle_generation: self.lifecycle_generation(),
            attempt: self.attempt().to_owned(),
            fence: self.fence_generation(),
            reservation_id: context.reservation_id.clone(),
            reservation_generation: context.reservation_generation,
            transfer_receipt: self.transfer_receipt().to_owned(),
            context_digest: context.context_digest.clone(),
            measurement_profile: context.measurement_profile.clone(),
        };
        if !identity_matches(&identity, &self.intent, &self.state)? {
            return Err(invalid("suffix identity does not match its owner"));
        }
        Ok(identity)
    }
}

const SUFFIX_SCHEMA: &str = "vlite.tenant-deployment.transfer-suffix.v1";

fn same_landed(left: &SuffixState, right: &SuffixState) -> bool {
    left.schema == SUFFIX_SCHEMA
        && right.schema == SUFFIX_SCHEMA
        && left.phase_two_id == right.phase_two_id
        && left.lifecycle_generation == right.lifecycle_generation
        && left.transfer_receipt == right.transfer_receipt
}

fn suffix_owned(journal: &Journal, owned: &SuffixOwned) -> Result<(), ApiError> {
    if journal.fence != owned.fence.epoch || journal.attempt.as_deref() != Some(owned.attempt()) {
        return Err(fence_stale());
    }
    if journal.closed {
        return Err(ended());
    }
    if journal
        .suffix
        .as_ref()
        .is_none_or(|state| !same_landed(state, &owned.state) || state.completion_digest.is_some())
    {
        return Err(state_invalid());
    }
    Ok(())
}

/// The log moved past the reference a single-flight step validated.
fn tail_changed() -> ApiError {
    conflict(
        "suffix_tail_changed",
        "the suffix log changed after it was validated; read it again",
    )
}

fn uncancelled(owned: &SuffixOwned) -> Result<(), ApiError> {
    if owned.cancellation_requested() {
        return Err(conflict(
            "operation_cancelled",
            "the cancelled suffix may settle evidence and persist Pending only",
        ));
    }
    Ok(())
}

fn identity_matches(
    identity: &contract::SuffixIdentity,
    intent: &Intent,
    state: &SuffixState,
) -> Result<bool, ApiError> {
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(state_invalid());
    };
    let target_digest = sha256_hex(&serde_json::to_vec(target).map_err(|_| state_invalid())?);
    Ok(identity.valid()
        && identity.operation_id == intent.operation_id
        && identity.tenant == intent.tenant_id
        && identity.request_digest == intent.request_digest
        && identity.target_digest == target_digest
        && identity.authority_store_id == target.authority_store_id
        && identity.authority_prefix == target.authority_prefix
        && identity.phase_two_id == state.phase_two_id
        && identity.lifecycle_generation == state.lifecycle_generation
        && identity.transfer_receipt == state.transfer_receipt)
}

fn bounded_journal(next: &Journal) -> Result<(), ApiError> {
    if next.generation == u64::MAX
        || serde_json::to_vec(next).map_err(|_| state_invalid())?.len() as u64 + 1 > MAX_BYTES
    {
        return Err(conflict(
            "suffix_capacity",
            "the suffix journal is at its bound",
        ));
    }
    Ok(())
}

impl Operations {
    pub(in crate::server) fn suffix_predecessor(
        &self,
        operation_id: &str,
    ) -> Result<SuffixPredecessor, ApiError> {
        if !is_hex(operation_id, 32) {
            return Err(invalid("operation ID is invalid"));
        }
        let (journal, _) = self.read_journal_at(operation_id, None)?;
        Ok(SuffixPredecessor {
            operation_id: operation_id.to_owned(),
            attempt: journal.attempt,
            fence: journal.fence,
            generation: journal.generation,
        })
    }

    pub(in crate::server) fn claim_suffix(
        &self,
        objects: &Objects,
        intent: &Intent,
        attempt: &str,
        landed: &TransferLanded,
        expected: &SuffixPredecessor,
    ) -> Result<SuffixOwned, ApiError> {
        self.claim_suffix_with(objects, intent, attempt, landed, expected, true)
    }

    /// DD-009 E7 item 0 amendment 3 P3: the claim a staged suffix run
    /// takes, exactly `attempt` at `fence`, which `transfer-stage` printed
    /// for the predecessor `expected`. It refuses `fence_stale` unless
    /// `fence` is `expected`'s fence plus one, and whenever the journal
    /// already names `attempt`: it never adopts a lost acknowledgement, so
    /// two runs given one stage cannot both hold its grant. A lost
    /// acknowledgement costs a new stage. It refuses `operation_cancelled`
    /// once cancellation was requested, before writing anything, so the
    /// attempt settling the cancellation keeps its grant.
    pub(in crate::server) fn claim_staged_suffix(
        &self,
        objects: &Objects,
        intent: &Intent,
        attempt: &str,
        fence: u64,
        landed: &TransferLanded,
        expected: &SuffixPredecessor,
    ) -> Result<SuffixOwned, ApiError> {
        if expected.fence.checked_add(1) != Some(fence) {
            return Err(fence_stale());
        }
        self.claim_suffix_with(objects, intent, attempt, landed, expected, false)
    }

    /// The suffix claim from the predecessor `expected`. Only with `adopt`
    /// does the exact CAS made from that predecessor settle its own lost
    /// acknowledgement; without it, a journal naming `attempt` refuses.
    fn claim_suffix_with(
        &self,
        objects: &Objects,
        intent: &Intent,
        attempt: &str,
        landed: &TransferLanded,
        expected: &SuffixPredecessor,
        adopt: bool,
    ) -> Result<SuffixOwned, ApiError> {
        if !text(attempt) || attempt.len() > 128 {
            return Err(invalid("actuator attempt is invalid"));
        }
        let Payload::Transfer {
            target, tenant_id, ..
        } = &intent.payload
        else {
            return Err(state_invalid());
        };
        if self.load(&intent.operation_id)?.intent != *intent {
            return Err(state_invalid());
        }
        if landed.operation_id() != intent.operation_id
            || landed.lifecycle_generation() != target.lifecycle_generation
            || tenant_id != &intent.tenant_id
            || expected.operation_id != intent.operation_id
            || !target.valid()
        {
            return Err(state_invalid());
        }
        let check_slot = || {
            let (snapshot, _) = objects.read()?;
            let Some(entry) = snapshot.lifecycle(&intent.tenant_id) else {
                return Err(not_owner());
            };
            let Slot::Reserved {
                operation_id,
                kind: Kind::Transfer,
                request_digest,
                cancellation_requested,
                ..
            } = &entry.slot
            else {
                return Err(not_owner());
            };
            if operation_id != &intent.operation_id
                || request_digest != &intent.request_digest
                || DecimalU64::from(entry.generation) != landed.lifecycle_generation()
            {
                return Err(not_owner());
            }
            if landed.headless() && snapshot.record_for(&intent.tenant_id).is_none() {
                return Err(conflict(
                    "suffix_headless",
                    "the unrouted headless transfer ends at T",
                ));
            }
            Ok((*cancellation_requested, entry.generation))
        };
        // A staged run never claims a cancelled transfer (S3's B4 review
        // F1): its claim would fence out the attempt settling the
        // cancellation. Both reads before the CAS refuse, so a refused stage
        // writes nothing. The adopting claim settles under a cancellation
        // (ruling D5), and every claim's final read captures a later request.
        let claimable = || {
            let (cancelled, generation) = check_slot()?;
            if cancelled && !adopt {
                return Err(conflict(
                    "operation_cancelled",
                    "cancellation was requested, so a staged suffix run claims nothing; the attempt settling it keeps its grant",
                ));
            }
            Ok(generation)
        };
        let lifecycle_generation = claimable()?;
        let state = SuffixState {
            schema: SUFFIX_SCHEMA.to_owned(),
            phase_two_id: landed.phase_two_id().to_owned(),
            lifecycle_generation,
            transfer_receipt: landed.receipt().to_owned(),
            events: None,
            completion_digest: None,
        };
        let epoch = expected.fence.checked_add(1).ok_or_else(state_invalid)?;
        let generation = expected
            .generation
            .checked_add(1)
            .ok_or_else(state_invalid)?;
        let held = self.update_journal_at(&intent.operation_id, None, |journal| {
            claimable()?;
            if journal.closed {
                return Err(ended());
            }
            if journal.suffix.as_ref().is_some_and(|prior| {
                !same_landed(prior, &state) || prior.completion_digest.is_some()
            }) {
                return Err(state_invalid());
            }
            // Only the exact CAS made from this predecessor can settle a
            // lost acknowledgement. Never refresh a losing predecessor.
            if journal.attempt.as_deref() == Some(attempt) {
                if !adopt {
                    return Err(fence_stale());
                }
                if journal.fence == epoch
                    && journal.generation == generation
                    && journal.suffix.is_some()
                {
                    return Ok((None, ()));
                }
            }
            if journal.attempt != expected.attempt
                || journal.fence != expected.fence
                || journal.generation != expected.generation
            {
                return Err(fence_stale());
            }
            let mut next = journal.clone();
            next.attempt = Some(attempt.to_owned());
            next.fence = epoch;
            if next.suffix.is_none() {
                next.suffix = Some(state.clone());
            }
            bounded_journal(&next)?;
            Ok((Some(next), ()))
        });
        held?;
        self.raise_mark(&intent.operation_id, epoch)?;
        let (journal, _) = self.read_journal_at(&intent.operation_id, Some(epoch))?;
        let owned = SuffixOwned {
            operation_id: intent.operation_id.clone(),
            fence: Fence {
                attempt: attempt.to_owned(),
                epoch,
            },
            state,
            cancellation_requested: check_slot()?.0,
            intent: intent.clone(),
        };
        suffix_owned(&journal, &owned)?;
        let (mark, _) = self.read_mark(owned.operation_id())?;
        if mark != epoch {
            return Err(fence_stale());
        }
        Ok(owned)
    }

    pub(in crate::server) fn suffix_holds(&self, owned: &SuffixOwned) -> Result<(), ApiError> {
        let (journal, _) = self.read_journal_at(owned.operation_id(), Some(owned.fence.epoch))?;
        suffix_owned(&journal, owned)?;
        uncancelled(owned)
    }

    pub(in crate::server) fn append_suffix_event(
        &self,
        owned: &SuffixOwned,
        event: &contract::SuffixEvent,
    ) -> Result<contract::EventRef, ApiError> {
        self.append_suffix_event_at(owned, event, None)
    }

    /// The E7 entry requirement (E6 review 8323edf5 ruling 3, per-grant
    /// single flight): [`Self::append_suffix_event`], only while the log's
    /// last reference is still exactly `tail`, the one the caller
    /// validated. No event the same grant appends meanwhile can come
    /// between that validation and `event`. A lost acknowledgement is
    /// adopted only as `tail`'s direct successor. Anything else refuses
    /// `suffix_tail_changed` and writes nothing.
    pub(in crate::server) fn append_suffix_event_after(
        &self,
        owned: &SuffixOwned,
        event: &contract::SuffixEvent,
        tail: &contract::EventRef,
    ) -> Result<contract::EventRef, ApiError> {
        self.append_suffix_event_at(owned, event, Some(tail))
    }

    fn append_suffix_event_at(
        &self,
        owned: &SuffixOwned,
        event: &contract::SuffixEvent,
        tail: Option<&contract::EventRef>,
    ) -> Result<contract::EventRef, ApiError> {
        if !identity_matches(event.identity(), &owned.intent, &owned.state)?
            || event.identity().attempt != owned.attempt()
            || event.identity().fence != owned.fence_generation()
        {
            return Err(invalid("suffix event identity does not match its owner"));
        }
        if !event.settling() {
            uncancelled(owned)?;
        }
        let reference =
            self.update_journal_at(owned.operation_id(), Some(owned.fence.epoch), |journal| {
                suffix_owned(journal, owned)?;
                let log = self.suffix_log(journal)?;
                if let Some(last) = log.events.last().filter(|last| last.event == *event) {
                    if tail.is_some_and(|tail| {
                        last.reference.parent.as_ref() != Some(&tail.digest)
                            || last.reference.sequence != tail.sequence + 1
                    }) {
                        return Err(tail_changed());
                    }
                    return Ok((
                        None,
                        contract::EventRef {
                            sequence: last.reference.sequence,
                            digest: log
                                .references
                                .last()
                                .ok_or_else(state_invalid)?
                                .digest
                                .clone(),
                            parent: last.reference.parent.clone(),
                        },
                    ));
                }
                if log.references.len() >= contract::MAX_EVENTS {
                    return Err(conflict(
                        "suffix_capacity",
                        "the suffix event history is full",
                    ));
                }
                if tail.is_some_and(|tail| log.references.last() != Some(tail)) {
                    return Err(tail_changed());
                }
                let payload = contract::EventPayload {
                    schema: contract::EVENT_SCHEMA.to_owned(),
                    reference: contract::EventPosition {
                        sequence: log.references.len() as u64 + 1,
                        parent: log
                            .references
                            .last()
                            .map(|reference| reference.digest.clone()),
                    },
                    event: event.clone(),
                };
                let bytes = payload.encode().map_err(invalid)?;
                let reference = contract::EventRef {
                    sequence: payload.reference.sequence,
                    parent: payload.reference.parent,
                    digest: sha256_hex(&bytes),
                };
                let name = self.suffix_event_name(owned.operation_id(), &reference.digest);
                self.create(&name, &bytes)?;
                if self.get(&name)?.is_none_or(|(stored, _)| stored != bytes) {
                    return Err(indeterminate());
                }
                let mut next = journal.clone();
                next.suffix
                    .as_mut()
                    .ok_or_else(state_invalid)?
                    .events
                    .get_or_insert_with(Vec::new)
                    .push(reference.clone());
                bounded_journal(&next)?;
                Ok((Some(next), reference))
            })?;
        let log = self.read_suffix_events(owned.operation_id())?;
        if !log.references.contains(&reference) {
            return Err(indeterminate());
        }
        let (journal, _) = self.read_journal_at(owned.operation_id(), Some(owned.fence.epoch))?;
        suffix_owned(&journal, owned)?;
        Ok(reference)
    }

    pub(in crate::server) fn read_suffix_events(
        &self,
        operation_id: &str,
    ) -> Result<contract::SuffixLog, ApiError> {
        if !is_hex(operation_id, 32) {
            return Err(invalid("operation ID is invalid"));
        }
        let (journal, _) = self.read_journal_at(operation_id, None)?;
        self.suffix_log(&journal)
    }

    fn suffix_event_name(&self, operation_id: &str, digest: &str) -> String {
        self.name(operation_id, &format!("suffix-events/{digest}.json"))
    }

    fn suffix_log(&self, journal: &Journal) -> Result<contract::SuffixLog, ApiError> {
        let state = journal.suffix.as_ref().ok_or_else(state_invalid)?;
        if state.schema != SUFFIX_SCHEMA
            || !contract::digest(&state.transfer_receipt)
            || !contract::valid_text(&state.phase_two_id)
            || state.lifecycle_generation == 0
            || state
                .completion_digest
                .as_ref()
                .is_some_and(|digest| !contract::digest(digest))
        {
            return Err(state_invalid());
        }
        let references = state.events.clone().unwrap_or_default();
        if references.len() > contract::MAX_EVENTS {
            return Err(state_invalid());
        }
        let intent = self.load(&journal.operation_id)?.intent;
        let mut events: Vec<contract::EventPayload> = Vec::with_capacity(references.len());
        let mut parent = None;
        for (index, reference) in references.iter().enumerate() {
            if reference.sequence != index as u64 + 1
                || reference.parent != parent
                || !contract::digest(&reference.digest)
            {
                return Err(state_invalid());
            }
            let (bytes, _) = self
                .get(&self.suffix_event_name(&journal.operation_id, &reference.digest))?
                .ok_or_else(state_invalid)?;
            if sha256_hex(&bytes) != reference.digest {
                return Err(state_invalid());
            }
            let payload = contract::EventPayload::decode(&bytes).map_err(|_| state_invalid())?;
            let identity = payload.event.identity();
            if payload.reference.sequence != reference.sequence
                || payload.reference.parent != reference.parent
                || !identity_matches(identity, &intent, state)?
                || identity.fence > journal.fence
                || events
                    .last()
                    .is_some_and(|last| last.event.identity().fence > identity.fence)
            {
                return Err(state_invalid());
            }
            parent = Some(reference.digest.clone());
            events.push(payload);
        }
        Ok(contract::SuffixLog { references, events })
    }

    /// Closes the suffix `owned` holds with `completion`, over exactly the
    /// `SealPrepared` reference `sealed` that the seal committed or
    /// validated. Inside the journal's compare-and-swap, that event must
    /// still be the log's last, and be this owner's (the E7 entry
    /// requirement, per-grant single flight). An event the same grant
    /// appended after it refuses `suffix_tail_changed`, so the suffix never
    /// closes over a tail its seal did not validate.
    pub(in crate::server) fn close_transfer_suffix(
        &self,
        owned: &SuffixOwned,
        completion: &ResolvedSuffixCompletion,
        sealed: &contract::EventRef,
    ) -> Result<(), ApiError> {
        uncancelled(owned)?;
        if !contract::digest(completion.digest()) {
            return Err(invalid("suffix completion digest is invalid"));
        }
        self.update_journal_at(owned.operation_id(), Some(owned.fence.epoch), |journal| {
            suffix_owned(journal, owned)?;
            let log = self.suffix_log(journal)?;
            if journal
                .steps
                .iter()
                .any(|step| matches!(step.outcome, StepOutcome::Uncertain {}))
            {
                return Err(conflict(
                    "prior_action_unknown",
                    "settle every action before closing the suffix",
                ));
            }
            let owners_seal = matches!(
                log.events.last().map(|payload| &payload.event),
                Some(contract::SuffixEvent::SealPrepared { identity, .. })
                    if identity.attempt == owned.attempt()
                        && identity.fence == owned.fence_generation()
            );
            if !owners_seal || log.references.last() != Some(sealed) {
                return Err(tail_changed());
            }
            let mut next = journal.clone();
            next.closed = true;
            next.suffix
                .as_mut()
                .ok_or_else(state_invalid)?
                .completion_digest = Some(completion.digest().to_owned());
            bounded_journal(&next)?;
            Ok((Some(next), ()))
        })?;
        let (journal, _) = self.read_journal_at(owned.operation_id(), Some(owned.fence.epoch))?;
        if !journal.closed
            || journal.attempt.as_deref() != Some(owned.attempt())
            || journal.fence != owned.fence.epoch
            || journal
                .suffix
                .as_ref()
                .and_then(|state| state.completion_digest.as_deref())
                != Some(completion.digest())
        {
            return Err(indeterminate());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "journal_tests.rs"]
mod tests;
