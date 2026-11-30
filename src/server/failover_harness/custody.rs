//! HA:ITEM-044 offline prerequisite (test-only model, not a fence): exclusive
//! ACA mutation custody for one failover target, and durable reconciliation
//! of dispatched or unknown-outcome mutations before authority transfer.
//!
//! One ledger object per target app records which custodian may mutate the
//! app and every mutation it may have dispatched. A custodian obtains custody
//! (`claim`, or `take_over` with the generation it read); every mutation is
//! journaled as in flight by a compare-and-swap *before* it may be sent
//! (`begin_dispatch`), with a fresh token so an unknown write is attributed
//! only by exact readback; and `seal_for_transfer` closes the ledger only when
//! no recorded mutation remains in flight and none could activate the app.
//!
//! What the ledger orders is Blob writes, not ARM. It cannot stop a paused or
//! stale process that already holds a dispatch ticket, nor see a mutation
//! that bypassed it. Hence the rules:
//!
//! * A *quiescing* mutation (stop, deactivate, delete) settles only through a
//!   readback port reporting a terminal ARM state; a delayed duplicate can
//!   still land afterwards and stop or delete a replacement app, threatening
//!   availability and data. Its effects are not fenced by this model.
//! * An *activating* mutation (create, update, start, activate) that may have
//!   been dispatched blocks the seal permanently: a delayed landing could
//!   restart the old writer after transfer, and no provider guarantee that it
//!   cannot is established. There is deliberately no drain proof to clear it.
//!
//! A successful seal returns [`TransferPrecondition`], which lists what it
//! does *not* establish ([`Unresolved`]) and is accepted by nothing: it is
//! necessary, never sufficient, and no writer-fence proof. Not wired to the
//! failover journal, `failover::execute`, the tenant worker or any ARM call.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::server::cloud_backup::{Cond, ObjectStore, StoreError, random_hex};

const SCHEMA: &str = "vlite.aca-custody-model/1";
const MAX_BYTES: u64 = 64 * 1024;
const MAX_ACTIONS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CustodyError {
    /// Another custodian holds the target.
    Held,
    /// The caller's custody was superseded or never existed.
    Stale,
    /// The ledger is sealed for transfer; no new mutation or takeover.
    Sealed,
    /// An action id is reused; a mutation is never re-dispatched.
    Duplicate,
    /// A recorded mutation may still be in flight.
    InFlight,
    /// An activating mutation may have been dispatched; nothing clears it.
    ActivationUndrained,
    Conflict,
    Invalid,
    Corrupt,
    Unavailable,
    Indeterminate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Effect {
    Quiescing,
    Activating,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum ActionState {
    InFlight { token: String },
    Settled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Action {
    id: String,
    effect: Effect,
    generation: u64,
    state: ActionState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: String,
    target: String,
    custodian: String,
    generation: u64,
    sealed: bool,
    actions: Vec<Action>,
}

/// The caller's custody, minted only by this module from a durable write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Custody {
    custodian: String,
    generation: u64,
}

/// A recorded dispatch; the model cannot prevent reuse by a stale holder.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct DispatchTicket {
    pub action: String,
    pub token: String,
}

/// What a readback port observed for one mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Readback {
    Terminal,
    Pending,
}

/// ARM readback seam; `Err` is an unknown outcome and settles nothing.
pub(super) trait ArmReadback {
    fn readback(&self, target: &str, action: &str) -> Result<Readback, ()>;
}

/// Guarantees a sealed ledger does not provide.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unresolved {
    /// A mutation that bypassed the ledger (portal, CLI, another tool).
    OutOfBandMutation,
    /// A paused ticket holder's quiescing mutation landing after the seal.
    DelayedQuiescingLanding,
    /// Mutations dispatched before this ledger existed.
    PreCustodyMutation,
    /// The platform reactivating a revision on its own.
    PlatformReactivation,
    /// A complete, fresh, server-verified stop of every old revision.
    WriterFence,
}

const UNRESOLVED: &[Unresolved] = &[
    Unresolved::OutOfBandMutation,
    Unresolved::DelayedQuiescingLanding,
    Unresolved::PreCustodyMutation,
    Unresolved::PlatformReactivation,
    Unresolved::WriterFence,
];

/// A sealed ledger's version. Necessary for transfer, never sufficient.
#[derive(Debug)]
pub(super) struct TransferPrecondition {
    pub etag: String,
    pub generation: u64,
    pub unresolved: &'static [Unresolved],
}

pub(super) struct CustodyLedger {
    store: Arc<dyn ObjectStore>,
    name: String,
    target: String,
}

impl CustodyLedger {
    pub fn new(
        store: Arc<dyn ObjectStore>,
        prefix: &str,
        target: &str,
    ) -> Result<Self, CustodyError> {
        if target.is_empty() || target.len() > 512 || target.chars().any(char::is_control) {
            return Err(CustodyError::Invalid);
        }
        if !prefix.is_empty() && (!prefix.ends_with('/') || prefix.contains("//")) {
            return Err(CustodyError::Invalid);
        }
        Ok(Self {
            store,
            name: format!("{prefix}aca-custody.json"),
            target: target.into(),
        })
    }

    /// Creates the ledger with a fresh custodian; refuses an existing one.
    pub fn claim(&self) -> Result<Custody, CustodyError> {
        let next = Ledger {
            schema: SCHEMA.into(),
            target: self.target.clone(),
            custodian: token()?,
            generation: 1,
            sealed: false,
            actions: Vec::new(),
        };
        match self.write(&next, Cond::Create) {
            Ok(_) => Ok(custody(&next)),
            Err(CustodyError::Conflict) => Err(CustodyError::Held),
            Err(error) => Err(error),
        }
    }

    /// Supersedes the custodian of `expected_generation`. In-flight actions
    /// are inherited, never forgotten; the old custodian's later writes lose.
    pub fn take_over(&self, expected_generation: u64) -> Result<Custody, CustodyError> {
        let (mut ledger, etag) = self.read()?;
        if ledger.sealed {
            return Err(CustodyError::Sealed);
        }
        if ledger.generation != expected_generation {
            return Err(CustodyError::Stale);
        }
        ledger.generation = ledger
            .generation
            .checked_add(1)
            .ok_or(CustodyError::Invalid)?;
        ledger.custodian = token()?;
        self.write(&ledger, Cond::Match(&etag))?;
        Ok(custody(&ledger))
    }

    /// Journals one mutation in flight. Only `Ok` permits sending it; any
    /// error (including `Indeterminate`) means it must not be sent.
    pub fn begin_dispatch(
        &self,
        custody: &Custody,
        action: &str,
        effect: Effect,
    ) -> Result<DispatchTicket, CustodyError> {
        if action.is_empty()
            || action.len() > 64
            || !action
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(CustodyError::Invalid);
        }
        let (mut ledger, etag) = self.owned(custody)?;
        if ledger.actions.iter().any(|known| known.id == action) {
            return Err(CustodyError::Duplicate);
        }
        if ledger.actions.len() >= MAX_ACTIONS {
            return Err(CustodyError::Invalid);
        }
        let token = token()?;
        ledger.actions.push(Action {
            id: action.into(),
            effect,
            generation: ledger.generation,
            state: ActionState::InFlight {
                token: token.clone(),
            },
        });
        self.write(&ledger, Cond::Match(&etag))?;
        Ok(DispatchTicket {
            action: action.into(),
            token,
        })
    }

    /// Settles in-flight quiescing actions the port reports terminal; returns
    /// how many actions remain unsettled. Activating actions never settle.
    pub fn reconcile(
        &self,
        custody: &Custody,
        port: &dyn ArmReadback,
    ) -> Result<usize, CustodyError> {
        let (mut ledger, etag) = self.owned(custody)?;
        let mut changed = false;
        for action in &mut ledger.actions {
            if action.effect == Effect::Quiescing
                && matches!(action.state, ActionState::InFlight { .. })
                && port.readback(&self.target, &action.id) == Ok(Readback::Terminal)
            {
                action.state = ActionState::Settled;
                changed = true;
            }
        }
        if changed {
            self.write(&ledger, Cond::Match(&etag))?;
        }
        Ok(ledger
            .actions
            .iter()
            .filter(|action| matches!(action.state, ActionState::InFlight { .. }))
            .count())
    }

    /// Closes the ledger to further mutation and takeover. Idempotent for the
    /// sealing custodian.
    pub fn seal_for_transfer(
        &self,
        custody: &Custody,
    ) -> Result<TransferPrecondition, CustodyError> {
        let (mut ledger, etag) = self.read()?;
        if ledger.custodian != custody.custodian || ledger.generation != custody.generation {
            return Err(CustodyError::Stale);
        }
        let etag = if ledger.sealed {
            etag
        } else {
            if ledger
                .actions
                .iter()
                .any(|a| a.effect == Effect::Activating)
            {
                return Err(CustodyError::ActivationUndrained);
            }
            if ledger
                .actions
                .iter()
                .any(|a| matches!(a.state, ActionState::InFlight { .. }))
            {
                return Err(CustodyError::InFlight);
            }
            ledger.sealed = true;
            self.write(&ledger, Cond::Match(&etag))?
        };
        Ok(TransferPrecondition {
            etag,
            generation: ledger.generation,
            unresolved: UNRESOLVED,
        })
    }

    fn owned(&self, custody: &Custody) -> Result<(Ledger, String), CustodyError> {
        let (ledger, etag) = self.read()?;
        if ledger.custodian != custody.custodian || ledger.generation != custody.generation {
            return Err(CustodyError::Stale);
        }
        if ledger.sealed {
            return Err(CustodyError::Sealed);
        }
        Ok((ledger, etag))
    }

    fn read(&self) -> Result<(Ledger, String), CustodyError> {
        match self.store.get(&self.name, MAX_BYTES) {
            Ok(blob) => Ok((self.decode(&blob.bytes)?, blob.etag)),
            Err(StoreError::NotFound) => Err(CustodyError::Stale),
            Err(StoreError::Unknown(_)) => Err(CustodyError::Indeterminate),
            Err(StoreError::Conflict | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(CustodyError::Unavailable)
            }
        }
    }

    /// One conditional write, never repeated. After an unknown or lost
    /// write only an exact readback of `next` proves it landed; every next
    /// state carries a fresh token or custodian, or is idempotent.
    fn write(&self, next: &Ledger, cond: Cond<'_>) -> Result<String, CustodyError> {
        let bytes = serde_json::to_vec(next).map_err(|_| CustodyError::Invalid)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(CustodyError::Invalid);
        }
        let error = match self.store.put(&self.name, &bytes, cond) {
            Ok(etag) => return Ok(etag),
            Err(error @ (StoreError::Conflict | StoreError::Unknown(_))) => error,
            Err(StoreError::NotFound | StoreError::Failed(_) | StoreError::TooLarge) => {
                return Err(CustodyError::Unavailable);
            }
        };
        match self.read() {
            Ok((stored, etag)) if stored == *next => Ok(etag),
            Ok(_) if error == StoreError::Conflict => Err(CustodyError::Conflict),
            Err(CustodyError::Corrupt) => Err(CustodyError::Corrupt),
            _ => Err(CustodyError::Indeterminate),
        }
    }

    fn decode(&self, bytes: &[u8]) -> Result<Ledger, CustodyError> {
        let ledger: Ledger = serde_json::from_slice(bytes).map_err(|_| CustodyError::Corrupt)?;
        let mut ids: Vec<&str> = ledger.actions.iter().map(|a| a.id.as_str()).collect();
        ids.sort_unstable();
        if ledger.schema != SCHEMA
            || ledger.target != self.target
            || ledger.generation == 0
            || !is_token(&ledger.custodian)
            || ledger.actions.len() > MAX_ACTIONS
            || ids.windows(2).any(|pair| pair[0] == pair[1])
            || ledger.actions.iter().any(|action| {
                action.generation == 0
                    || action.generation > ledger.generation
                    || matches!(&action.state, ActionState::InFlight { token } if !is_token(token))
                    || (action.effect == Effect::Activating && action.state == ActionState::Settled)
            })
            || (ledger.sealed
                && ledger.actions.iter().any(|action| {
                    action.effect == Effect::Activating
                        || matches!(action.state, ActionState::InFlight { .. })
                }))
        {
            return Err(CustodyError::Corrupt);
        }
        Ok(ledger)
    }
}

fn custody(ledger: &Ledger) -> Custody {
    Custody {
        custodian: ledger.custodian.clone(),
        generation: ledger.generation,
    }
}

fn token() -> Result<String, CustodyError> {
    let first = random_hex().map_err(|_| CustodyError::Unavailable)?;
    let second = random_hex().map_err(|_| CustodyError::Unavailable)?;
    Ok(first + &second)
}

fn is_token(text: &str) -> bool {
    text.len() == 32
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Mutex};

    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};

    const TARGET: &str =
        "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer";
    const NAME: &str = "test/aca-custody.json";

    fn ledger(memory: &Arc<Memory>) -> CustodyLedger {
        CustodyLedger::new(memory.clone(), "test/", TARGET).unwrap()
    }

    fn stored(memory: &Memory) -> Ledger {
        serde_json::from_slice(&memory.raw(NAME).unwrap()).unwrap()
    }

    /// Fake ARM readback; an absent entry is an unknown outcome.
    #[derive(Default)]
    struct Port(Mutex<BTreeMap<String, Readback>>);

    impl Port {
        fn set(&self, action: &str, readback: Readback) {
            self.0.lock().unwrap().insert(action.into(), readback);
        }
    }

    impl ArmReadback for Port {
        fn readback(&self, target: &str, action: &str) -> Result<Readback, ()> {
            assert_eq!(target, TARGET);
            self.0.lock().unwrap().get(action).copied().ok_or(())
        }
    }

    #[test]
    fn custody_is_exclusive_and_a_takeover_needs_the_current_generation() {
        let memory = Arc::new(Memory::default());
        let first = ledger(&memory).claim().unwrap();
        assert_eq!(ledger(&memory).claim(), Err(CustodyError::Held));
        assert_eq!(ledger(&memory).take_over(2), Err(CustodyError::Stale));
        let second = ledger(&memory).take_over(1).unwrap();
        assert_ne!(first.custodian, second.custodian);
        assert_eq!(second.generation, 2);
        assert_eq!(
            ledger(&memory).begin_dispatch(&first, "stop-r1", Effect::Quiescing),
            Err(CustodyError::Stale)
        );
        assert_eq!(
            ledger(&memory).seal_for_transfer(&first).unwrap_err(),
            CustodyError::Stale
        );
        assert!(stored(&memory).actions.is_empty());
    }

    #[test]
    fn an_unknown_claim_is_attributed_only_by_exact_readback() {
        for (fault, landed) in [(Fault::Before, false), (Fault::After, true)] {
            let memory = Arc::new(Memory::default());
            memory.fault(Op::Put, "aca-custody", fault, 0, 1);
            let result = ledger(&memory).claim();
            if landed {
                let custody = result.unwrap();
                assert_eq!(stored(&memory).custodian, custody.custodian);
            } else {
                assert_eq!(result, Err(CustodyError::Indeterminate));
                assert!(memory.names().is_empty());
                ledger(&memory).claim().unwrap();
            }
        }
    }

    #[test]
    fn an_unknown_dispatch_record_never_permits_sending_unless_proven() {
        for (fault, landed) in [(Fault::Before, false), (Fault::After, true)] {
            let memory = Arc::new(Memory::default());
            let custody = ledger(&memory).claim().unwrap();
            memory.fault(Op::Put, "aca-custody", fault, 0, 1);
            let result = ledger(&memory).begin_dispatch(&custody, "stop-r1", Effect::Quiescing);
            let actions = stored(&memory).actions;
            if landed {
                let ticket = result.unwrap();
                assert_eq!(
                    actions[0].state,
                    ActionState::InFlight {
                        token: ticket.token
                    }
                );
            } else {
                assert_eq!(result, Err(CustodyError::Indeterminate));
                assert!(actions.is_empty());
            }
        }
    }

    #[test]
    fn a_crash_after_dispatch_blocks_the_seal_until_a_terminal_readback() {
        let memory = Arc::new(Memory::default());
        let custody = ledger(&memory).claim().unwrap();
        ledger(&memory)
            .begin_dispatch(&custody, "stop-r1", Effect::Quiescing)
            .unwrap();
        ledger(&memory)
            .begin_dispatch(&custody, "stop-r2", Effect::Quiescing)
            .unwrap();
        // Restart: only the durable ledger and the external port remain.
        let port = Port::default();
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
            CustodyError::InFlight
        );
        assert_eq!(ledger(&memory).reconcile(&custody, &port), Ok(2));
        port.set("stop-r1", Readback::Terminal);
        port.set("stop-r2", Readback::Pending);
        assert_eq!(ledger(&memory).reconcile(&custody, &port), Ok(1));
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
            CustodyError::InFlight
        );
        assert_eq!(
            ledger(&memory).begin_dispatch(&custody, "stop-r1", Effect::Quiescing),
            Err(CustodyError::Duplicate)
        );
        port.set("stop-r2", Readback::Terminal);
        assert_eq!(ledger(&memory).reconcile(&custody, &port), Ok(0));
        let sealed = ledger(&memory).seal_for_transfer(&custody).unwrap();
        assert_eq!(sealed.generation, 1);
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap().etag,
            sealed.etag
        );
    }

    #[test]
    fn an_unknown_reconcile_write_settles_nothing_unless_it_landed() {
        for (fault, landed) in [(Fault::Before, false), (Fault::After, true)] {
            let memory = Arc::new(Memory::default());
            let custody = ledger(&memory).claim().unwrap();
            ledger(&memory)
                .begin_dispatch(&custody, "stop-r1", Effect::Quiescing)
                .unwrap();
            let port = Port::default();
            port.set("stop-r1", Readback::Terminal);
            memory.fault(Op::Put, "aca-custody", fault, 0, 1);
            let result = ledger(&memory).reconcile(&custody, &port);
            let settled = stored(&memory).actions[0].state == ActionState::Settled;
            assert_eq!(settled, landed);
            assert_eq!(
                result,
                if landed {
                    Ok(0)
                } else {
                    Err(CustodyError::Indeterminate)
                }
            );
        }
    }

    #[test]
    fn a_takeover_racing_a_dispatch_record_leaves_the_stale_custodian_unable_to_send() {
        let memory = Arc::new(Memory::default());
        let first = ledger(&memory).claim().unwrap();
        let racer = memory.clone();
        memory.hook(Op::Put, "aca-custody", move || {
            ledger(&racer).take_over(1).unwrap();
        });
        assert_eq!(
            ledger(&memory).begin_dispatch(&first, "start-r1", Effect::Activating),
            Err(CustodyError::Conflict)
        );
        let current = stored(&memory);
        assert_eq!(current.generation, 2);
        assert!(current.actions.is_empty());
        let second = custody(&current);
        ledger(&memory).seal_for_transfer(&second).unwrap();
    }

    #[test]
    fn a_takeover_inherits_in_flight_mutations_and_must_reconcile_them() {
        let memory = Arc::new(Memory::default());
        let first = ledger(&memory).claim().unwrap();
        ledger(&memory)
            .begin_dispatch(&first, "stop-r1", Effect::Quiescing)
            .unwrap();
        let second = ledger(&memory).take_over(1).unwrap();
        let port = Port::default();
        port.set("stop-r1", Readback::Terminal);
        assert_eq!(
            ledger(&memory).reconcile(&first, &port),
            Err(CustodyError::Stale)
        );
        assert_eq!(
            ledger(&memory).seal_for_transfer(&second).unwrap_err(),
            CustodyError::InFlight
        );
        assert_eq!(ledger(&memory).reconcile(&second, &port), Ok(0));
        ledger(&memory).seal_for_transfer(&second).unwrap();
    }

    #[test]
    fn a_possibly_dispatched_activation_blocks_transfer_for_every_custodian() {
        let memory = Arc::new(Memory::default());
        let first = ledger(&memory).claim().unwrap();
        ledger(&memory)
            .begin_dispatch(&first, "update-writer", Effect::Activating)
            .unwrap();
        let port = Port::default();
        port.set("update-writer", Readback::Terminal);
        assert_eq!(ledger(&memory).reconcile(&first, &port), Ok(1));
        let second = ledger(&memory).take_over(1).unwrap();
        assert_eq!(ledger(&memory).reconcile(&second, &port), Ok(1));
        assert_eq!(
            ledger(&memory).seal_for_transfer(&second).unwrap_err(),
            CustodyError::ActivationUndrained
        );
        assert!(!stored(&memory).sealed);
    }

    #[test]
    fn a_seal_and_a_dispatch_record_have_exactly_one_winner() {
        // The dispatch record lands first: the seal loses its CAS.
        let memory = Arc::new(Memory::default());
        let custody = ledger(&memory).claim().unwrap();
        let (racer, held) = (memory.clone(), custody.clone());
        memory.hook(Op::Put, "aca-custody", move || {
            ledger(&racer)
                .begin_dispatch(&held, "stop-r1", Effect::Quiescing)
                .unwrap();
        });
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
            CustodyError::Conflict
        );
        assert!(!stored(&memory).sealed);
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
            CustodyError::InFlight
        );

        // The seal lands first: the dispatch record loses and nothing is sent.
        let memory = Arc::new(Memory::default());
        let custody = ledger(&memory).claim().unwrap();
        let (racer, held) = (memory.clone(), custody.clone());
        memory.hook(Op::Put, "aca-custody", move || {
            ledger(&racer).seal_for_transfer(&held).unwrap();
        });
        assert_eq!(
            ledger(&memory).begin_dispatch(&custody, "stop-r1", Effect::Quiescing),
            Err(CustodyError::Conflict)
        );
        let sealed = stored(&memory);
        assert!(sealed.sealed && sealed.actions.is_empty());
        assert_eq!(
            ledger(&memory).begin_dispatch(&custody, "stop-r1", Effect::Quiescing),
            Err(CustodyError::Sealed)
        );
        assert_eq!(ledger(&memory).take_over(1), Err(CustodyError::Sealed));
    }

    #[test]
    fn a_sealed_ledger_does_not_cover_a_paused_ticket_or_out_of_band_mutation() {
        let memory = Arc::new(Memory::default());
        let first = ledger(&memory).claim().unwrap();
        // The first custodian holds a ticket but pauses before sending it.
        let paused = ledger(&memory)
            .begin_dispatch(&first, "stop-r1", Effect::Quiescing)
            .unwrap();
        let second = ledger(&memory).take_over(1).unwrap();
        let port = Port::default();
        port.set("stop-r1", Readback::Terminal);
        ledger(&memory).reconcile(&second, &port).unwrap();
        let sealed = ledger(&memory).seal_for_transfer(&second).unwrap();
        // The ledger cannot revoke the ticket: only its effect class bounds it.
        assert_eq!(paused.action, "stop-r1");
        for residual in [
            Unresolved::DelayedQuiescingLanding,
            Unresolved::OutOfBandMutation,
            Unresolved::PreCustodyMutation,
            Unresolved::PlatformReactivation,
            Unresolved::WriterFence,
        ] {
            assert!(sealed.unresolved.contains(&residual));
        }
    }

    #[test]
    fn unreadable_or_tampered_ledgers_refuse_without_being_replaced() {
        let memory = Arc::new(Memory::default());
        let custody = ledger(&memory).claim().unwrap();
        memory.fault(Op::Get, "aca-custody", Fault::Before, 0, 1);
        assert_eq!(
            ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
            CustodyError::Indeterminate
        );

        let original = stored(&memory);
        let mut tampered = original.clone();
        tampered.actions.push(Action {
            id: "update-writer".into(),
            effect: Effect::Activating,
            generation: 1,
            state: ActionState::Settled,
        });
        let mut sealed_in_flight = original.clone();
        sealed_in_flight.sealed = true;
        sealed_in_flight.actions.push(Action {
            id: "stop-r1".into(),
            effect: Effect::Quiescing,
            generation: 1,
            state: ActionState::InFlight {
                token: "0".repeat(32),
            },
        });
        let mut other_target = original;
        other_target.target = "/subscriptions/sub/other".into();
        for bad in [tampered, sealed_in_flight, other_target] {
            let bytes = serde_json::to_vec(&bad).unwrap();
            memory.set_raw(NAME, &bytes);
            assert_eq!(
                ledger(&memory).seal_for_transfer(&custody).unwrap_err(),
                CustodyError::Corrupt
            );
            assert_eq!(ledger(&memory).take_over(1), Err(CustodyError::Corrupt));
            assert_eq!(memory.raw(NAME).unwrap(), bytes);
        }
    }
}
