use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::api::{self, Intent, OperationIntent, OperationPhase, Status, TerminalOutcome};
use crate::server::cloud_backup::{Cond, ObjectStore, StoreError};

const SCHEMA: &str = "vlite.failover-operation/1";
const MAX_RECORD_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OperationError {
    Conflict,
    Invalid,
    Corrupt,
    Unavailable,
    Indeterminate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AcceptedOperation {
    pub intent: OperationIntent,
    pub status: Status,
    pub etag: String,
    pub replayed: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OperationRecord {
    schema: String,
    intent: OperationIntent,
    status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    execution: Option<phase_two::Execution>,
}

pub(super) struct OperationJournal {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

impl OperationJournal {
    pub fn new(
        store: Arc<dyn ObjectStore>,
        prefix: impl Into<String>,
    ) -> Result<Self, OperationError> {
        let prefix = prefix.into();
        if !valid_prefix(&prefix) {
            return Err(OperationError::Invalid);
        }
        Ok(Self { store, prefix })
    }

    pub fn accept(
        &self,
        principal: &str,
        key: &str,
        intent: &Intent,
    ) -> Result<AcceptedOperation, OperationError> {
        let operation =
            OperationIntent::accept(principal, key, intent, None).map_err(map_intent_error)?;
        let name = self.object_name(&operation.operation_id)?;
        let record = OperationRecord {
            schema: SCHEMA.into(),
            status: initial_status(&operation),
            intent: operation.clone(),
            execution: None,
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| OperationError::Invalid)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(OperationError::Invalid);
        }

        match self.store.put(&name, &bytes, Cond::Create) {
            Ok(etag) => Ok(AcceptedOperation {
                intent: operation,
                status: record.status,
                etag,
                replayed: false,
            }),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                self.reconcile_create(&name, &operation)
            }
            Err(StoreError::NotFound | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(OperationError::Unavailable)
            }
        }
    }

    pub fn status(&self, operation_id: &str) -> Result<Option<AcceptedOperation>, OperationError> {
        let name = self.object_name(operation_id)?;
        match self.store.get(&name, MAX_RECORD_BYTES) {
            Ok(blob) => {
                let record = decode_record(&blob.bytes)?;
                validate_record(&record, operation_id)?;
                Ok(Some(AcceptedOperation {
                    intent: record.intent,
                    status: record.status,
                    etag: blob.etag,
                    replayed: true,
                }))
            }
            Err(StoreError::NotFound) => Ok(None),
            Err(StoreError::Unknown(_)) => Err(OperationError::Indeterminate),
            Err(StoreError::Conflict | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(OperationError::Unavailable)
            }
        }
    }

    /// Cancel a not-yet-reserved intent. This cannot cancel a dispatch,
    /// release a lifecycle slot or change authority. A retry of the same
    /// principal and precondition is safe after an unknown write.
    pub fn cancel_accepted(
        &self,
        operation_id: &str,
        principal: &str,
        expected_generation: u64,
    ) -> Result<AcceptedOperation, OperationError> {
        let current = self.status(operation_id)?.ok_or(OperationError::Conflict)?;
        let initial = initial_status(&current.intent);
        if current.intent.principal != principal
            || initial.operation_generation != expected_generation.into()
        {
            return Err(OperationError::Conflict);
        }
        let status = cancelled_status(&current.intent);
        if current.status == status {
            return Ok(current);
        }
        if current.status != initial {
            return Err(OperationError::Conflict);
        }

        let record = OperationRecord {
            schema: SCHEMA.into(),
            intent: current.intent,
            status,
            execution: None,
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| OperationError::Invalid)?;
        if bytes.len() as u64 > MAX_RECORD_BYTES {
            return Err(OperationError::Invalid);
        }
        let name = self.object_name(operation_id)?;
        match self.store.put(&name, &bytes, Cond::Match(&current.etag)) {
            Ok(etag) => Ok(AcceptedOperation {
                intent: record.intent,
                status: record.status,
                etag,
                replayed: false,
            }),
            Err(error @ (StoreError::Conflict | StoreError::Unknown(_))) => {
                // Never repeat the write here. Only the exact retained
                // intent and terminal state prove this transition landed.
                match self.status(operation_id) {
                    Ok(Some(stored))
                        if stored.intent == record.intent && stored.status == record.status =>
                    {
                        Ok(stored)
                    }
                    Ok(_) if matches!(error, StoreError::Conflict) => Err(OperationError::Conflict),
                    Err(OperationError::Corrupt) => Err(OperationError::Corrupt),
                    _ => Err(OperationError::Indeterminate),
                }
            }
            Err(StoreError::NotFound | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(OperationError::Unavailable)
            }
        }
    }

    fn reconcile_create(
        &self,
        name: &str,
        candidate: &OperationIntent,
    ) -> Result<AcceptedOperation, OperationError> {
        match self.store.get(name, MAX_RECORD_BYTES) {
            Ok(blob) => {
                let record = decode_record(&blob.bytes)?;
                validate_record(&record, &candidate.operation_id)?;
                if record.intent != *candidate {
                    return Err(OperationError::Conflict);
                }
                Ok(AcceptedOperation {
                    intent: record.intent,
                    status: record.status,
                    etag: blob.etag,
                    replayed: true,
                })
            }
            Err(StoreError::NotFound | StoreError::Unknown(_)) => {
                Err(OperationError::Indeterminate)
            }
            Err(StoreError::Conflict | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(OperationError::Unavailable)
            }
        }
    }

    fn object_name(&self, operation_id: &str) -> Result<String, OperationError> {
        if operation_id.len() != 64
            || !operation_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(OperationError::Invalid);
        }
        Ok(format!(
            "{}failover-operations/{operation_id}.json",
            self.prefix
        ))
    }
}

fn initial_status(operation: &OperationIntent) -> Status {
    Status {
        operation_id: operation.operation_id.clone(),
        attempt_id: None,
        phase: OperationPhase::Accepted,
        operation_generation: 1u64.into(),
        lifecycle_generation: operation.intent.target.lifecycle_generation,
        report_generation: 0u64.into(),
        report: None,
        text: None,
        acknowledgement: None,
        refusal_code: None,
        indeterminate: false,
        terminal: None,
    }
}

fn cancelled_status(operation: &OperationIntent) -> Status {
    Status {
        phase: OperationPhase::Cancelled,
        operation_generation: 2u64.into(),
        terminal: Some(TerminalOutcome::Cancelled),
        ..initial_status(operation)
    }
}

pub(super) fn valid_prefix(prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    if prefix.starts_with('/') || prefix.contains('\\') || !prefix.ends_with('/') {
        return false;
    }
    prefix[..prefix.len() - 1].split('/').all(|component| {
        !component.is_empty()
            && component != "."
            && component != ".."
            && component
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    })
}

fn decode_record(bytes: &[u8]) -> Result<OperationRecord, OperationError> {
    serde_json::from_slice(bytes).map_err(|_| OperationError::Corrupt)
}

fn validate_record(record: &OperationRecord, operation_id: &str) -> Result<(), OperationError> {
    let request = serde_json::to_vec(&record.intent.intent).map_err(|_| OperationError::Corrupt)?;
    if record.schema != SCHEMA
        || record.intent.operation_id != operation_id
        || record.intent.request_digest != format!("{:x}", Sha256::digest(request))
    {
        return Err(OperationError::Corrupt);
    }
    match &record.execution {
        Some(execution) => phase_two::validate(&record.intent, &record.status, execution)?,
        None if record.status == initial_status(&record.intent)
            || record.status == cancelled_status(&record.intent) => {}
        None => return Err(OperationError::Corrupt),
    }
    Ok(())
}

#[path = "failover_phase_two.rs"]
pub(in crate::server) mod phase_two;

fn map_intent_error(error: api::IntentError) -> OperationError {
    match error {
        api::IntentError::Conflict => OperationError::Conflict,
        api::IntentError::Invalid => OperationError::Invalid,
    }
}

/// HA:ITEM-044 test-only ACA mutation custody model; not a fence and not
/// connected to this journal (see the module notes).
#[cfg(test)]
#[path = "failover_harness/custody.rs"]
mod custody;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::server::{
        cloud_backup::fake::{Fault, Memory, Op},
        failover::api::{Mode, TargetBinding},
    };

    fn intent() -> Intent {
        Intent {
            target: TargetBinding {
                target_id: "dedicated-writer".into(),
                app_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer".into(),
                environment_resource_id: "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env".into(),
                installation_id: "installation".into(),
                scope_id: "scope".into(),
                lineage: "0123456789abcdef".into(),
                authority_store_id: "trusted-store".into(),
                authority_prefix: "test/".into(),
                route_receipt_digest: "a".repeat(64),
                lifecycle_generation: u64::MAX.into(),
            },
            reason: "operator-requested recovery".into(),
            mode: Mode::Unplanned,
            diagnostics: None,
        }
    }

    fn journal(memory: &Arc<Memory>) -> OperationJournal {
        OperationJournal::new(memory.clone(), "test/").unwrap()
    }

    fn object_name(operation_id: &str) -> String {
        format!("test/failover-operations/{operation_id}.json")
    }

    #[test]
    fn accepts_and_replays_the_same_intent_after_reopen() {
        let memory = Arc::new(Memory::default());
        let first = journal(&memory)
            .accept("operator", "key-1", &intent())
            .unwrap();
        let reopened = journal(&memory)
            .accept("operator", "key-1", &intent())
            .unwrap();

        assert!(!first.replayed);
        assert!(reopened.replayed);
        assert_eq!(first.intent, reopened.intent);
        assert_eq!(first.status, reopened.status);
        assert_eq!(first.status.phase, OperationPhase::Accepted);
        assert_eq!(
            memory.names(),
            vec![object_name(&first.intent.operation_id)]
        );
    }

    #[test]
    fn refuses_reuse_of_an_idempotency_key_for_a_different_intent() {
        let memory = Arc::new(Memory::default());
        let first = journal(&memory)
            .accept("operator", "key-1", &intent())
            .unwrap();
        let mut changed = intent();
        changed.reason = "different request".into();

        assert_eq!(
            journal(&memory).accept("operator", "key-1", &changed),
            Err(OperationError::Conflict)
        );
        assert_eq!(
            memory.names(),
            vec![object_name(&first.intent.operation_id)]
        );
    }

    #[test]
    fn reconciles_an_unknown_create_result_from_the_durable_record() {
        let memory = Arc::new(Memory::default());
        memory.fault(Op::Put, "failover-operations", Fault::After, 0, 1);

        let accepted = journal(&memory)
            .accept("operator", "key-1", &intent())
            .unwrap();

        assert!(accepted.replayed);
        assert_eq!(accepted.status.phase, OperationPhase::Accepted);
        assert!(
            journal(&memory)
                .status(&accepted.intent.operation_id)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn leaves_an_unknown_unapplied_create_indeterminate() {
        let memory = Arc::new(Memory::default());
        memory.fault(Op::Put, "failover-operations", Fault::Before, 0, 1);

        assert_eq!(
            journal(&memory).accept("operator", "key-1", &intent()),
            Err(OperationError::Indeterminate)
        );
        assert!(memory.names().is_empty());
    }

    #[test]
    fn refuses_ambiguous_control_prefixes() {
        let memory = Arc::new(Memory::default());

        assert!(matches!(
            OperationJournal::new(memory, "test//"),
            Err(OperationError::Invalid)
        ));
    }

    #[test]
    fn refuses_an_oversized_intent_before_writing() {
        let memory = Arc::new(Memory::default());
        let mut oversized = intent();
        oversized.reason = "x".repeat(MAX_RECORD_BYTES as usize);

        assert_eq!(
            journal(&memory).accept("operator", "key-1", &oversized),
            Err(OperationError::Invalid)
        );
        assert!(memory.names().is_empty());
    }

    #[test]
    fn reports_unknown_status_reads_as_indeterminate() {
        let memory = Arc::new(Memory::default());
        let accepted = journal(&memory)
            .accept("operator", "key-1", &intent())
            .unwrap();
        memory.fault(Op::Get, "failover-operations", Fault::Before, 0, 1);

        assert_eq!(
            journal(&memory).status(&accepted.intent.operation_id),
            Err(OperationError::Indeterminate)
        );
    }

    #[test]
    fn refuses_corrupt_records_without_replacing_them() {
        let memory = Arc::new(Memory::default());
        let candidate = crate::server::failover::api::OperationIntent::accept(
            "operator",
            "key-1",
            &intent(),
            None,
        )
        .unwrap();
        let name = object_name(&candidate.operation_id);
        let corrupt = br#"{"schema":"vlite.failover-operation/999"}"#;
        memory.set_raw(&name, corrupt);

        assert_eq!(
            journal(&memory).accept("operator", "key-1", &intent()),
            Err(OperationError::Corrupt)
        );
        assert_eq!(memory.raw(&name).as_deref(), Some(corrupt.as_slice()));
    }

    #[test]
    fn cancels_only_the_accepted_generation_and_replays_after_restart() {
        let memory = Arc::new(Memory::default());
        let accepted = journal(&memory)
            .accept("operator", "key", &intent())
            .unwrap();
        let id = &accepted.intent.operation_id;
        assert_eq!(
            journal(&memory).cancel_accepted(id, "other-operator", 1),
            Err(OperationError::Conflict)
        );
        assert_eq!(
            journal(&memory).cancel_accepted(id, "operator", 2),
            Err(OperationError::Conflict)
        );
        let cancelled = journal(&memory).cancel_accepted(id, "operator", 1).unwrap();
        assert_eq!(cancelled.status.phase, OperationPhase::Cancelled);
        assert_eq!(cancelled.status.operation_generation, 2u64.into());
        assert_ne!(accepted.etag, cancelled.etag);
        assert_eq!(
            journal(&memory)
                .cancel_accepted(id, "operator", 1)
                .unwrap()
                .etag,
            cancelled.etag
        );
        assert_eq!(
            journal(&memory)
                .accept("operator", "key", &intent())
                .unwrap()
                .status,
            cancelled.status
        );
        assert_eq!(
            journal(&memory).cancel_accepted(id, "operator", 2),
            Err(OperationError::Conflict)
        );
        assert_eq!(memory.names(), vec![object_name(id)]);
    }

    #[test]
    fn reconciles_only_a_proven_cancellation_after_an_unknown_put() {
        for (fault, applied) in [(Fault::Before, false), (Fault::After, true)] {
            let memory = Arc::new(Memory::default());
            let accepted = journal(&memory)
                .accept("operator", "key", &intent())
                .unwrap();
            let id = &accepted.intent.operation_id;
            memory.fault(Op::Put, "failover-operations", fault, 0, 1);
            let result = journal(&memory).cancel_accepted(id, "operator", 1);
            let durable = journal(&memory).status(id).unwrap().unwrap();
            if applied {
                assert_eq!(result.unwrap(), durable);
                assert_eq!(durable.status.phase, OperationPhase::Cancelled);
            } else {
                assert_eq!(result, Err(OperationError::Indeterminate));
                assert_eq!(durable.status, accepted.status);
            }
        }
    }

    #[test]
    fn a_concurrent_exact_cancel_wins_the_cas_without_a_second_write() {
        let memory = Arc::new(Memory::default());
        let accepted = journal(&memory)
            .accept("operator", "key", &intent())
            .unwrap();
        let id = accepted.intent.operation_id;
        let concurrent = Arc::clone(&memory);
        let concurrent_id = id.clone();
        memory.hook(Op::Put, "failover-operations", move || {
            assert!(
                !journal(&concurrent)
                    .cancel_accepted(&concurrent_id, "operator", 1)
                    .unwrap()
                    .replayed
            );
        });
        let outcome = journal(&memory)
            .cancel_accepted(&id, "operator", 1)
            .unwrap();
        assert!(outcome.replayed);
        assert_eq!(outcome.status.phase, OperationPhase::Cancelled);
        assert_eq!(outcome, journal(&memory).status(&id).unwrap().unwrap());
    }

    #[test]
    fn refuses_tampered_intent_or_phase_without_replacing_the_record() {
        for field in ["intent", "status"] {
            let memory = Arc::new(Memory::default());
            let accepted = journal(&memory)
                .accept("operator", "key", &intent())
                .unwrap();
            let id = &accepted.intent.operation_id;
            let name = object_name(id);
            let mut record: serde_json::Value =
                serde_json::from_slice(&memory.raw(&name).unwrap()).unwrap();
            if field == "intent" {
                record["intent"]["intent"]["reason"] = "changed".into();
            } else {
                record["status"]["phase"] = "transfer_prepared".into();
            }
            let bytes = serde_json::to_vec(&record).unwrap();
            memory.set_raw(&name, &bytes);
            assert_eq!(journal(&memory).status(id), Err(OperationError::Corrupt));
            assert_eq!(
                journal(&memory).cancel_accepted(id, "operator", 1),
                Err(OperationError::Corrupt)
            );
            assert_eq!(memory.raw(&name).unwrap(), bytes);
        }
    }
}
