//! DD-009 slice E, E6: the seal and the release of a transfer whose suffix
//! completed (decision 23(f); rulings D4, D5 and D8; design report
//! 8e76c355, 3.3 steps 9-10 and 3.5).
//!
//! - The seal (the suffix's step 11) takes the completion only the driver
//!   resolves and reads it back from the suffix's log. It writes the
//!   transfer's completion manifest: an immutable object that binds the
//!   final E+1 route receipt, the completion (K3's `Closed` and S6's
//!   receipts) and the exact bytes of the terminal record to come (D4). It
//!   appends `SealPrepared` naming the manifest, closes the suffix, and
//!   only then creates the terminal record `Succeeded { receipt }`. Once the
//!   suffix is closed its terminal is frozen: any attempt recreates exactly
//!   those bytes from the manifest, with no claim.
//! - The release (D8) runs terminal, then guard, then slot, each from that
//!   exact history and each idempotent (`transfer::end_suffix`).
//! - No terminal under a cancellation (D5): a cancellation requested after
//!   T keeps the slot held, and the transfer is never sealed `Cancelled`.
use super::*;
use crate::server::failover::operations::phase_two::lifecycle::suffix::{
    ResolvedSuffixCompletion, contract,
};
use suffix_journal::SuffixOwned;

const MANIFEST_SCHEMA: &str = "vlite.tenant-deployment.transfer-completion.v1";

/// D4: a transfer's completion manifest, in its operation's immutable
/// terminal history at a name its digest addresses. A manifest no
/// committed `SealPrepared` names is retained evidence, not history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: String,
    operation_id: String,
    tenant_id: String,
    request_digest: String,
    /// L, the lifecycle generation the transfer's slot holds.
    lifecycle_generation: u64,
    phase_two_id: String,
    /// The SHA-256 of T's exact sealed bytes.
    transfer_receipt: String,
    /// The SHA-256 of `completion`'s bytes: the suffix's
    /// `completion_digest`.
    completion_digest: String,
    /// The completion the suffix's log committed last: its startup, its
    /// admission, its route, K3's `Closed` and S6's receipts.
    completion: contract::SuffixCompletion,
    /// The final E+1 route receipt: the terminal's `Succeeded { receipt }`.
    route_receipt: Receipt,
    /// The terminal record's `sealed_unix_ms`.
    sealed_unix_ms: u64,
    /// The SHA-256 of the exact terminal record bytes.
    terminal_digest: String,
}

impl Manifest {
    /// The terminal record this manifest freezes.
    fn terminal(&self) -> Result<Vec<u8>, ApiError> {
        serde_json::to_vec(&Terminal {
            schema: SCHEMA.to_owned(),
            operation_id: self.operation_id.clone(),
            tenant_id: self.tenant_id.clone(),
            request_digest: self.request_digest.clone(),
            outcome: TerminalOutcome::Succeeded {
                receipt: self.route_receipt.clone(),
            },
            sealed_unix_ms: self.sealed_unix_ms,
        })
        .map_err(|_| state_invalid())
    }

    /// `self` sealed at `at`: with that time and its terminal's digest.
    fn at(&self, at: u64) -> Result<Self, ApiError> {
        let mut manifest = self.clone();
        manifest.sealed_unix_ms = at;
        manifest.terminal_digest = sha256_hex(&manifest.terminal()?);
        Ok(manifest)
    }
}

/// The suffix's completion does not match what it binds: its log, its
/// owner, or the route its slot published.
fn mismatch() -> ApiError {
    conflict(
        "suffix_completion_mismatch",
        "the transfer suffix's completion does not match its committed evidence or the route its slot published; resume the suffix to resolve it again",
    )
}

fn cancelled() -> ApiError {
    conflict(
        "operation_cancelled",
        "a cancellation was requested after T, so the transfer is never sealed and stays reserved (nothing goes back past T)",
    )
}

fn unrouted() -> ApiError {
    conflict(
        "operation_not_terminal",
        "the transfer's successor route is not published yet",
    )
}

fn unsealed() -> ApiError {
    conflict(
        "operation_not_terminal",
        "the transfer's suffix has not sealed it",
    )
}

fn terminal_conflict() -> ApiError {
    conflict(
        "operation_terminal_conflict",
        "a different terminal record is already sealed",
    )
}

fn digest_of<T: Serialize>(value: &T) -> Result<String, ApiError> {
    Ok(sha256_hex(
        &serde_json::to_vec(value).map_err(|_| state_invalid())?,
    ))
}

/// The receipt of the transfer `intent`'s slot in `snapshot`: the slot it
/// reserved at L (`generation`), uncancelled (D5). `None` before its route
/// is published.
fn slot_receipt<'a>(
    snapshot: &'a Snapshot,
    intent: &Intent,
    generation: u64,
) -> Result<Option<&'a Receipt>, ApiError> {
    let entry = snapshot
        .lifecycle(&intent.tenant_id)
        .ok_or_else(not_owner)?;
    let Slot::Reserved {
        operation_id,
        kind: Kind::Transfer,
        request_digest,
        cancellation_requested,
        receipt,
        ..
    } = &entry.slot
    else {
        return Err(not_owner());
    };
    if *operation_id != intent.operation_id
        || *request_digest != intent.request_digest
        || entry.generation != generation
    {
        return Err(not_owner());
    }
    if *cancellation_requested {
        return Err(cancelled());
    }
    Ok(receipt.as_ref())
}

/// Whether `completion` names `receipt`, the tenant's route receipt, the
/// way the frozen route binding does (dd009-s5-prefix.md, "Slice E0"): its
/// exact serialized bytes, its generation A and its route, at the epoch its
/// startup claimed.
fn binds(
    completion: &contract::SuffixCompletion,
    tenant: &str,
    receipt: &Receipt,
) -> Result<bool, ApiError> {
    let route = &completion.route;
    Ok(
        route.receipt.locator == format!("control-state/lifecycle/{tenant}")
            && route.receipt.digest == digest_of(receipt)?
            && route.receipt.revision == receipt.generation.to_string()
            && route.generation == receipt.generation
            && route.route_digest == receipt.route_digest
            && completion.startup.epoch == receipt.epoch,
    )
}

/// The completion a suffix's log committed last, and the events after it.
struct Committed<'a> {
    identity: &'a contract::SuffixIdentity,
    completion: &'a contract::SuffixCompletion,
    after: &'a [contract::EventPayload],
}

/// The last `CompletionResolved` of `log`: it must carry the completion
/// whose digest is `digest`, and only `SealPrepared` may follow it.
fn committed<'a>(log: &'a contract::SuffixLog, digest: &str) -> Result<Committed<'a>, ApiError> {
    let (index, identity, completion) = log
        .events
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, payload)| match &payload.event {
            contract::SuffixEvent::CompletionResolved {
                identity,
                completion,
            } => Some((index, identity, &**completion)),
            _ => None,
        })
        .ok_or_else(mismatch)?;
    let after = &log.events[index + 1..];
    if digest_of(completion)? != digest
        || after
            .iter()
            .any(|payload| !matches!(payload.event, contract::SuffixEvent::SealPrepared { .. }))
    {
        return Err(mismatch());
    }
    Ok(Committed {
        identity,
        completion,
        after,
    })
}

/// The manifest a committed `SealPrepared` names, after `committed`'s
/// completion.
fn prepared<'a>(committed: &Committed<'a>) -> Option<&'a contract::ReceiptRef> {
    match committed.after.last().map(|payload| &payload.event) {
        Some(contract::SuffixEvent::SealPrepared { receipt, .. }) => Some(receipt),
        _ => None,
    }
}

impl Operations {
    fn manifest_name(&self, operation_id: &str, digest: &str) -> String {
        self.name(operation_id, &format!("transfer-completion/{digest}.json"))
    }

    /// Writes `manifest` create-only at the name its digest addresses and
    /// reads it back: its reference for `SealPrepared`.
    fn write_manifest(&self, manifest: &Manifest) -> Result<contract::ReceiptRef, ApiError> {
        let bytes = serde_json::to_vec(manifest).map_err(|_| state_invalid())?;
        let digest = sha256_hex(&bytes);
        let name = self.manifest_name(&manifest.operation_id, &digest);
        self.create(&name, &bytes)?;
        match self.get(&name)? {
            Some((stored, etag)) if stored == bytes => Ok(contract::ReceiptRef {
                locator: name,
                digest,
                revision: etag,
            }),
            Some(_) => Err(state_invalid()),
            None => Err(indeterminate()),
        }
    }

    /// The manifest `reference` names under `operation_id`: exactly the
    /// bytes its digest addresses.
    fn read_manifest(
        &self,
        operation_id: &str,
        reference: &contract::ReceiptRef,
    ) -> Result<Manifest, ApiError> {
        if reference.locator != self.manifest_name(operation_id, &reference.digest) {
            return Err(state_invalid());
        }
        let (bytes, _) = self.get(&reference.locator)?.ok_or_else(state_invalid)?;
        if sha256_hex(&bytes) != reference.digest {
            return Err(state_invalid());
        }
        Self::parse(&bytes)
    }

    /// DD-009 slice E, E6: seals the transfer `intent`, whose suffix `owned`
    /// resolved `completion`, `Succeeded` with its slot's final E+1 route
    /// receipt in `snapshot` (D4): the suffix's step 11.
    ///
    /// The slot must be the one the transfer reserved at L, uncancelled
    /// (D5: a cancellation requested after T is never sealed), with its
    /// route published. The log's last `CompletionResolved` must carry
    /// exactly `completion`, under this owner's attempt and fence, name that
    /// receipt (the frozen route binding), and be followed by
    /// `SealPrepared` events only.
    ///
    /// It writes the completion manifest, appends `SealPrepared` naming it
    /// and closes the suffix. A `SealPrepared` already committed after this
    /// completion froze its manifest and is reused, so a retry seals the
    /// same terminal bytes. Both writes are single flight (the E7 entry
    /// requirement): the append only follows the log's tail validated here,
    /// and the close only closes over that `SealPrepared`. An event the
    /// same grant appended meanwhile refuses `suffix_tail_changed` and
    /// leaves the suffix open, with custody held. Then the terminal is
    /// created from the manifest ([`Self::sealed_suffix`]). Once the suffix
    /// is closed this only finishes that, and refuses another completion.
    pub(in crate::server) fn seal_transfer_suffix(
        &self,
        intent: &Intent,
        owned: &SuffixOwned,
        completion: &ResolvedSuffixCompletion,
        snapshot: &Snapshot,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        if owned.operation_id() != intent.operation_id {
            return Err(state_invalid());
        }
        let journal = self.journal(&intent.operation_id)?;
        let state = journal.suffix.as_ref().ok_or_else(state_invalid)?;
        if journal.closed {
            if state.completion_digest.as_deref() != Some(completion.digest()) {
                return Err(mismatch());
            }
            return self.sealed_suffix(intent);
        }
        self.suffix_holds(owned)?;
        // A parsed control state's receipt always describes the published
        // route, for its own request, with no cancellation flag
        // (`valid_slot`), so the route the receipt names is the tenant's.
        let receipt =
            slot_receipt(snapshot, intent, owned.lifecycle_generation())?.ok_or_else(unrouted)?;
        let log = self.read_suffix_events(&intent.operation_id)?;
        let committed = committed(&log, completion.digest())?;
        if committed.identity.attempt != owned.attempt()
            || committed.identity.fence != owned.fence_generation()
            || !binds(committed.completion, &intent.tenant_id, receipt)?
        {
            return Err(mismatch());
        }
        let expected = Manifest {
            schema: MANIFEST_SCHEMA.to_owned(),
            operation_id: intent.operation_id.clone(),
            tenant_id: intent.tenant_id.clone(),
            request_digest: intent.request_digest.clone(),
            lifecycle_generation: owned.lifecycle_generation(),
            phase_two_id: state.phase_two_id.clone(),
            transfer_receipt: owned.transfer_receipt().to_owned(),
            completion_digest: completion.digest().to_owned(),
            completion: committed.completion.clone(),
            route_receipt: receipt.clone(),
            sealed_unix_ms: now,
            terminal_digest: String::new(),
        };
        // The E7 entry requirement (per-grant single flight): `SealPrepared`
        // is appended only right after the tail validated here, and the
        // close only closes over that exact `SealPrepared`.
        let tail = log.references.last().ok_or_else(state_invalid)?.clone();
        let sealed = match prepared(&committed) {
            Some(reference) => {
                let frozen = self.read_manifest(&intent.operation_id, reference)?;
                if frozen != expected.at(frozen.sealed_unix_ms)? {
                    return Err(mismatch());
                }
                tail
            }
            None => {
                let reference = self.write_manifest(&expected.at(now)?)?;
                self.append_suffix_event_after(
                    owned,
                    &contract::SuffixEvent::SealPrepared {
                        identity: committed.identity.clone(),
                        receipt: reference,
                    },
                    &tail,
                )?
            }
        };
        self.close_transfer_suffix(owned, completion, &sealed)?;
        self.sealed_suffix(intent)
    }

    /// Whether the transfer `operation_id`'s suffix closed: from then on
    /// only [`Self::sealed_suffix`] and the release act on it.
    pub(super) fn suffix_closed(&self, operation_id: &str) -> Result<bool, ApiError> {
        let journal = self.journal(operation_id)?;
        Ok(journal.closed
            && journal
                .suffix
                .is_some_and(|state| state.completion_digest.is_some()))
    }

    /// The terminal record of the transfer `intent` once its suffix closed,
    /// recreated if needed from the manifest its last `SealPrepared` froze:
    /// exactly those bytes, by any attempt and with no claim. The manifest
    /// must bind this operation, its suffix and the completion it closed
    /// with; a stored terminal must be exactly its bytes. Refuses
    /// `operation_not_terminal` until the suffix closed.
    pub(super) fn sealed_suffix(&self, intent: &Intent) -> Result<Sealed, ApiError> {
        let journal = self.journal(&intent.operation_id)?;
        let Some(state) = journal.suffix.as_ref() else {
            return Err(unsealed());
        };
        let Some(digest) = state
            .completion_digest
            .as_deref()
            .filter(|_| journal.closed)
        else {
            return Err(unsealed());
        };
        let log = self.read_suffix_events(&intent.operation_id)?;
        let committed = committed(&log, digest).map_err(|_| state_invalid())?;
        let reference = prepared(&committed).ok_or_else(state_invalid)?;
        let manifest = self.read_manifest(&intent.operation_id, reference)?;
        if manifest.schema != MANIFEST_SCHEMA
            || manifest.operation_id != intent.operation_id
            || manifest.tenant_id != intent.tenant_id
            || manifest.request_digest != intent.request_digest
            || manifest.lifecycle_generation != state.lifecycle_generation
            || manifest.phase_two_id != state.phase_two_id
            || manifest.transfer_receipt != state.transfer_receipt
            || manifest.completion_digest != digest
            || manifest.completion != *committed.completion
            || !binds(
                &manifest.completion,
                &intent.tenant_id,
                &manifest.route_receipt,
            )?
        {
            return Err(state_invalid());
        }
        let bytes = manifest.terminal()?;
        if sha256_hex(&bytes) != manifest.terminal_digest {
            return Err(state_invalid());
        }
        if self.read_terminal(&intent.operation_id)?.is_none() {
            self.create(&self.name(&intent.operation_id, "terminal.json"), &bytes)?;
        }
        let (terminal, stored) = self
            .read_terminal(&intent.operation_id)?
            .ok_or_else(indeterminate)?;
        if stored != manifest.terminal_digest {
            return Err(terminal_conflict());
        }
        Ok(Sealed {
            operation_id: terminal.operation_id,
            tenant_id: terminal.tenant_id,
            digest: stored,
            outcome: terminal.outcome,
        })
    }

    /// D8's last step: releases the slot of the transfer `intent` once its
    /// suffix sealed it ([`Self::sealed_suffix`], read again here): only the
    /// slot it reserved at L, uncancelled, holding the very receipt its
    /// terminal sealed (`release_lifecycle`). Idempotent: a slot already
    /// released with this terminal's digest is done.
    pub(super) fn release_suffix(
        &self,
        objects: &Objects,
        intent: &Intent,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        let sealed = self.sealed_suffix(intent)?;
        let generation = self
            .journal(&intent.operation_id)?
            .suffix
            .ok_or_else(state_invalid)?
            .lifecycle_generation;
        lifecycle_cas(
            objects,
            now,
            |snapshot| {
                matches!(
                    snapshot.lifecycle(&intent.tenant_id).map(|entry| &entry.slot),
                    Some(Slot::Released { operation_id, terminal_digest })
                        if *operation_id == intent.operation_id && terminal_digest == sealed.digest()
                )
            },
            |current| {
                slot_receipt(current, intent, generation)?;
                current.release_lifecycle(&sealed, None, now)
            },
        )?;
        Ok(sealed)
    }
}

#[cfg(test)]
#[path = "suffix_seal_tests.rs"]
pub(super) mod tests;
