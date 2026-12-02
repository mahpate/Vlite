//! DD-009 decision 23(a): the transfer verbs of `vlite-server
//! tenant-deployment` through the CLI core ([`run`]): `transfer-report`,
//! `transfer`, the `work` of a transfer and its `cancel`, each over the
//! target's coordination store ([`transfer::Authority`]), which is kept
//! apart from the control store here as in production.

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use super::*;
use crate::server::authority::{AuthorityStore, Claim, HeadRef, Record, WriterProfile};
use crate::server::control_state::Edit;
use crate::server::failover::{self, Profile};
use crate::server::tenant_provisioning::{
    guard::{self, Guards, Refusal, State},
    reader_inputs::{self, ReaderClass},
};

/// The target's coordination prefix and the identity of its store.
const AUTHORITY: &str = "authority/";
const STORE: &str = "https://vlitetarget.blob.core.windows.net/vlite-coordination";
/// A seeded install's tenant: never activated, so unrouted, and unknown to
/// the control state until its transfer reserves it.
const SEEDED: &str = "0123456789abcdef0123456789abcdef";
const LINEAGE: &str = "0123456789abcdef";
/// Bounds every wait of the racing tests: a regression fails, never hangs.
const WAIT: Duration = Duration::from_secs(60);

fn head(sequence: u64) -> HeadRef {
    HeadRef {
        epoch: 1,
        set_id: "20261118T000000Z-0123456789abcdef".into(),
        manifest_sha256: "c".repeat(64),
        index_sha256: Some("d".repeat(64)),
        sequence,
        chain_sha256: "e".repeat(64),
    }
}

/// Creates the authority record under `prefix` in `target` for `profile`
/// (`None`: a legacy target), served at E=1 by a writer that published its
/// head. Returns that writer's claim.
fn served(target: &Arc<Memory>, prefix: &str, profile: Option<WriterProfile>) -> Claim {
    let store = AuthorityStore::new(target.clone(), prefix.into());
    let created = store
        .create_profiled("installation", "scope", LINEAGE, profile)
        .unwrap();
    let (claim, claimed) = store.claim(&created, 42).unwrap();
    store.advance_head(&claim, &claimed, head(10)).unwrap();
    claim
}

/// A published control state that knows no tenant, and a target whose
/// authority is served at E=1 by the old writer (`writer`), in a store of
/// its own.
struct Lab {
    directory: tempfile::TempDir,
    control: Arc<Memory>,
    target: Arc<Memory>,
    writer: Claim,
}

impl Lab {
    fn new(profile: Option<WriterProfile>) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let control = Arc::new(Memory::default());
        Objects::new(control.clone(), CONTROL)
            .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
            .unwrap();
        let target = Arc::new(Memory::default());
        let writer = served(&target, AUTHORITY, profile);
        Self {
            directory,
            control,
            target,
            writer,
        }
    }

    fn managed() -> Self {
        Self::new(Some(WriterProfile::DisposableV1))
    }

    fn deployments(&self) -> Deployments {
        Deployments::new(self.control.clone(), CONTROL, PREFIX)
    }

    fn log(&self) -> audit::Log {
        audit::Log::open(self.directory.path()).unwrap()
    }

    fn report(&self, tenant: &str) -> Result<Value, ApiError> {
        let authority = authority(&self.target, AUTHORITY);
        run_on(
            &self.control,
            None,
            Command::TransferReport {
                tenant: tenant.into(),
                authority,
            },
        )
    }

    fn submit(&self, request: &Value) -> Result<Value, ApiError> {
        self.submit_over(AUTHORITY, request)
    }

    /// Submits `request` connected to the authority under `prefix`.
    fn submit_over(&self, prefix: &str, request: &Value) -> Result<Value, ApiError> {
        run_on(
            &self.control,
            Some(&self.log()),
            Command::Transfer {
                tenant: request["request"]["tenant_id"].as_str().unwrap().into(),
                request: request.to_string().into_bytes(),
                authority: authority(&self.target, prefix),
            },
        )
    }

    /// Submits `request`; the accepted operation's ID.
    fn reserved(&self, request: &Value) -> String {
        let submitted = self.submit(request).unwrap();
        assert_eq!(submitted["operation"]["phase"], "reserved", "{submitted}");
        submitted["operation"]["operation_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn work(&self, operation: &str, attempt: &str) -> Result<Value, ApiError> {
        work_on(
            &self.control,
            &self.target,
            Some(&self.log()),
            operation,
            attempt,
        )
    }

    fn status(&self, operation: &str) -> Value {
        run_on(
            &self.control,
            None,
            Command::Status {
                operation: operation.into(),
            },
        )
        .unwrap()
    }

    fn cancel(&self, operation: &str, key: &str) -> Result<Value, ApiError> {
        cancel_on(&self.control, &self.target, operation, key)
    }

    fn record(&self) -> Record {
        AuthorityStore::new(self.target.clone(), AUTHORITY.into())
            .read()
            .unwrap()
            .record
    }

    fn guards(&self) -> Guards {
        Guards::new(self.target.clone(), AUTHORITY)
    }

    /// The guard's state and holder.
    fn guard(&self) -> Option<(State, String)> {
        let guard = self.guards().current().unwrap()?;
        Some((guard.state, guard.operation_id))
    }

    fn snapshot(&self) -> Snapshot {
        Objects::new(self.control.clone(), CONTROL)
            .read()
            .unwrap()
            .0
    }

    /// The tenant's slot.
    fn slot(&self, tenant: &str) -> Option<Slot> {
        self.snapshot()
            .lifecycle(tenant)
            .map(|entry| entry.slot.clone())
    }

    /// The control state's writer-profile twins, as published.
    fn twins(&self) -> Value {
        let state: Value = serde_json::from_slice(&self.control.raw(CONTROL).unwrap()).unwrap();
        state["writer_profiles"].clone()
    }

    /// Every object of both stores, bytes included.
    fn objects(&self) -> [Vec<(String, Vec<u8>)>; 2] {
        [dump(&self.control), dump(&self.target)]
    }
}

fn dump(memory: &Memory) -> Vec<(String, Vec<u8>)> {
    memory
        .names()
        .into_iter()
        .map(|name| {
            let bytes = memory.raw(&name).unwrap();
            (name, bytes)
        })
        .collect()
}

fn authority(target: &Arc<Memory>, prefix: &str) -> transfer::Authority {
    transfer::Authority::new(target.clone(), prefix, STORE)
}

/// Runs `command` through the CLI core over the control store `control`.
fn run_on(
    control: &Arc<Memory>,
    log: Option<&audit::Log>,
    command: Command,
) -> Result<Value, ApiError> {
    let deployments = Deployments::new(control.clone(), CONTROL, PREFIX);
    run(
        &deployments,
        &tenants::Store::for_test(Vec::new()),
        log,
        command,
        NOW,
    )
}

fn work_on(
    control: &Arc<Memory>,
    target: &Arc<Memory>,
    log: Option<&audit::Log>,
    operation: &str,
    attempt: &str,
) -> Result<Value, ApiError> {
    run_on(
        control,
        log,
        Command::TransferWork {
            operation: operation.into(),
            attempt: attempt.into(),
            authority: authority(target, AUTHORITY),
        },
    )
}

/// Cancels `operation` from the command line with its current tokens.
fn cancel_on(
    control: &Arc<Memory>,
    target: &Arc<Memory>,
    operation: &str,
    key: &str,
) -> Result<Value, ApiError> {
    let status = run_on(
        control,
        None,
        Command::Status {
            operation: operation.into(),
        },
    )
    .unwrap();
    run_on(
        control,
        None,
        Command::TransferCancel {
            operation: operation.into(),
            request: cancel_request(&status["operation"], key),
            authority: authority(target, AUTHORITY),
        },
    )
}

fn cancel_request(operation: &Value, key: &str) -> Vec<u8> {
    json!({
        "idempotency_key": key,
        "expected_operation_generation": operation["operation_generation"],
        "expected_lifecycle_generation": operation["lifecycle_generation"],
    })
    .to_string()
    .into_bytes()
}

/// A transfer request as an operator builds it from `report`: the target
/// fields the report prints, the deployment's resource IDs and route
/// receipt, and the report's ID, epoch and revision as the acknowledgement.
fn request(key: &str, tenant: &str, report: &Value) -> Value {
    let target = &report["target"];
    json!({
        "idempotency_key": key,
        "request": {
            "kind": "transfer",
            "tenant_id": tenant,
            "target": {
                "target_id": "dedicated",
                "app_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer",
                "environment_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env",
                "installation_id": target["installation_id"],
                "scope_id": target["scope_id"],
                "lineage": target["lineage"],
                "authority_store_id": target["authority_store_id"],
                "authority_prefix": target["authority_prefix"],
                "route_receipt_digest": "a".repeat(64),
                "lifecycle_generation": target["lifecycle_generation"],
            },
            "acknowledgement": {
                "report_id": report["report"]["report_id"],
                "expected_epoch": report["report"]["epoch"].to_string(),
                "expected_revision": report["report"]["revision"],
            },
        },
    })
}

/// Rewrites object `name`'s JSON raw: new bytes, a new version.
fn edit_json(memory: &Memory, name: &str, edit: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&memory.raw(name).unwrap()).unwrap();
    edit(&mut value);
    memory.set_raw(name, &serde_json::to_vec(&value).unwrap());
}

/// Runs `fire` once, just before the transfer's phase-two record is written
/// while it stands at `transfer_pending`: the dispatch persisting
/// `Reconciling`, after its pre-dispatch checks passed and before T.
fn before_dispatch(control: &Arc<Memory>, fire: impl FnOnce() + Send + 'static) {
    let memory = control.clone();
    control.hook(Op::Put, "failover-operations/", move || {
        let pending = memory
            .names()
            .iter()
            .filter(|name| name.contains("failover-operations/"))
            .filter_map(|name| memory.raw(name))
            .any(|bytes| {
                serde_json::from_slice::<Value>(&bytes)
                    .is_ok_and(|record| record["status"]["phase"] == "transfer_pending")
            });
        if pending {
            fire();
        } else {
            before_dispatch(&memory, fire);
        }
    });
}

/// Runs the work of `operation` (attempt `worker-1`) on a thread of its own
/// while `during` runs here. The work pauses just before its dispatch
/// persists `Reconciling`; `during` gets `release`, which lets it persist
/// `Reconciling` and returns once it has. The work then waits again, and
/// takes its next step only after `during` returned. Returns both results.
fn race<T>(
    lab: &Lab,
    operation: &str,
    during: impl FnOnce(Box<dyn FnOnce() + Send>) -> T,
) -> (T, Result<Value, ApiError>) {
    let (paused, on_pause) = mpsc::channel();
    let (go, on_go) = mpsc::channel::<()>();
    let (persisted, on_persisted) = mpsc::channel();
    let (done, on_done) = mpsc::channel::<()>();
    let control = lab.control.clone();
    before_dispatch(&lab.control, move || {
        paused.send(()).unwrap();
        on_go.recv_timeout(WAIT).expect("released");
        // The next request is the work's own, after `Reconciling` landed:
        // `during` is blocked in `release` until it signals.
        control.hook_nth(0, move || {
            persisted.send(()).unwrap();
            on_done.recv_timeout(WAIT).expect("during returned");
        });
    });
    std::thread::scope(|scope| {
        let (control, target) = (lab.control.clone(), lab.target.clone());
        let work = scope.spawn(move || work_on(&control, &target, None, operation, "worker-1"));
        on_pause
            .recv_timeout(WAIT)
            .expect("the work reached its dispatch");
        let release = Box::new(move || {
            go.send(()).unwrap();
            on_persisted
                .recv_timeout(WAIT)
                .expect("the dispatch persisted Reconciling");
        });
        let result = during(release);
        // Drops a release `during` never fired, so the work fails at once.
        lab.target.hook(Op::Delete, "\0", || {});
        lab.control.hook(Op::Delete, "\0", || {});
        done.send(()).unwrap();
        (result, work.join().unwrap())
    })
}

/// DD-009 decision 23(a): the managed transfer end to end. `transfer-report`
/// reads the authority once and writes nothing: the loss report phase two
/// will publish, its managed text (no zero-replica assertion: E+1 fences
/// the old writer whether or not it runs), the `disposable-v1` profile and
/// the target fields to bind. `transfer` accepts the request built from it,
/// reserves the seeded tenant and binds the target, writing nothing to the
/// target's store; a replay is the same operation and writes nothing.
/// `work` runs steps 1-6 to T and the handoff: E=2 with the head as its
/// base, no writer and the marker kept; the guard write-enabled for the
/// successor, while no transfer is admitted; the slot still held. T is
/// journaled once with its receipt and audited, and the status reads it
/// back with the text the operator acknowledged. A retry by the same
/// attempt returns the same receipt, a fresh attempt is refused
/// (`actuator_fence_unproven`), and T never runs again.
#[test]
fn dd009_the_transfer_verbs_move_a_managed_target_to_its_next_epoch() {
    let lab = Lab::managed();
    let observed = lab.record();
    let before = lab.objects();
    let report = lab.report(SEEDED).unwrap();
    assert_eq!(lab.objects(), before, "transfer-report writes nothing");
    assert_eq!(report["profile"], "disposable-v1");
    assert_eq!(report["report"]["epoch"], 1);
    assert_eq!(report["report"]["revision"], observed.revision.as_str());
    assert_eq!(
        report["target"],
        json!({
            "installation_id": "installation", "scope_id": "scope", "lineage": LINEAGE,
            "authority_store_id": STORE, "authority_prefix": AUTHORITY,
            "lifecycle_generation": "1",
        })
    );
    assert_eq!(
        report["tenant"],
        json!({"routed": false, "reserved": false})
    );
    let text = report["text"].as_str().unwrap();
    let rendered = failover::report_from(
        &AuthorityStore::new(lab.target.clone(), AUTHORITY.into())
            .read()
            .unwrap(),
        None,
        None,
    )
    .unwrap()
    .render_for(Profile::Managed);
    assert_eq!(text, rendered);
    assert!(
        text.contains("epoch 2") && text.contains("whether or not it is still running"),
        "{text}"
    );
    assert!(!text.contains("zero replicas"), "{text}");

    let request = request("transfer-1", SEEDED, &report);
    let submitted = lab.submit(&request).unwrap();
    assert_eq!(submitted["duplicate"], false);
    let operation = &submitted["operation"];
    assert_eq!(operation["kind"], "transfer");
    assert_eq!(operation["phase"], "reserved");
    assert!(
        operation["next_step"]
            .as_str()
            .unwrap()
            .starts_with("run tenant-deployment work --operation"),
        "{operation}"
    );
    let id = operation["operation_id"].as_str().unwrap().to_owned();
    let snapshot = lab.snapshot();
    let entry = snapshot.lifecycle(SEEDED).unwrap();
    assert_eq!(entry.generation, 1);
    assert!(
        matches!(&entry.slot, Slot::Reserved {
            operation_id, kind: Kind::Transfer, cancellation_requested: false, receipt: None, ..
        } if *operation_id == id),
        "{:?}",
        entry.slot
    );
    assert_eq!(
        snapshot.writer_profile(SEEDED),
        Some(WriterProfile::DisposableV1)
    );
    let binding = lab.deployments().ops.binding(&id).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(&binding.target).unwrap(),
        request["request"]["target"]
    );
    assert_eq!(binding.guard_bound, None);
    assert_eq!(
        lab.objects()[1],
        before[1],
        "the verb never writes the target's store"
    );
    let objects = lab.objects();
    let again = lab.submit(&request).unwrap();
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["operation"]["operation_id"], id.as_str());
    assert_eq!(lab.objects(), objects, "a replay writes nothing");

    let worked = lab.work(&id, "worker-1").unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    assert_eq!(worked["audit_recorded"], true);
    let transfer = &worked["transfer"];
    assert_eq!(transfer["epoch"], 2);
    assert_eq!(transfer["journal_recorded"], true);
    let receipt = transfer["receipt_digest"].as_str().unwrap().to_owned();
    assert!(is_hex(&receipt, 64), "{receipt}");
    assert_eq!(
        worked["operation"]["phase"], "reserved",
        "the slot stays held"
    );
    assert!(
        worked["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("T landed"),
        "{worked}"
    );
    let landed = lab.record();
    assert_eq!(landed.epoch, 2);
    assert_eq!(landed.base, observed.head);
    assert!(landed.head.is_none() && landed.writer_id.is_none());
    assert_eq!(landed.writer_profile, Some(WriterProfile::DisposableV1));
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    assert_eq!(lab.guards().check_write_enable(), Ok(()), "the successor");
    assert_eq!(lab.guards().check_transfer(), Err(Refusal::Reserved));
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, .. }) if operation_id == id
    ));
    let journal = lab.deployments().ops.journal(&id).unwrap();
    assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
    assert!(
        matches!(journal.steps.as_slice(), [step]
            if step.action.operation == "transfer"
                && step.action.resource == format!("authority:{STORE}/{AUTHORITY}")
                && step.outcome == StepOutcome::Settled { observed: receipt.clone() }),
        "{:?}",
        journal.steps
    );
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["stage"], "landed");
    assert_eq!(status["transfer"]["epoch"], 2);
    assert_eq!(status["transfer"]["receipt_digest"], receipt.as_str());
    assert_eq!(
        status["transfer"]["phase_two_operation_id"],
        transfer["phase_two_operation_id"]
    );
    assert_eq!(
        status["transfer"]["status"]["text"], report["text"],
        "phase two published the text the operator acknowledged"
    );
    let events = lab.log().tail(10).unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["event"] == "tenant_deployment_accepted" && e["operation_id"] == id.as_str())
    );
    let attempt = events
        .iter()
        .find(|e| e["event"] == "tenant_deployment_attempt")
        .unwrap();
    assert_eq!(attempt["outcome"], "transferred");
    assert_eq!(attempt["epoch"], 2);
    assert_eq!(attempt["receipt_digest"], receipt.as_str());
    assert_eq!(attempt["journal_recorded"], true);

    let objects = lab.objects();
    let retried = lab.work(&id, "worker-1").unwrap();
    assert_eq!(retried["transfer"]["receipt_digest"], receipt.as_str());
    assert_eq!(lab.objects(), objects, "a retry writes nothing");
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven");
    assert!(
        error.message.ends_with(&format!(
            "; operation {id}, attempt worker-2, outcome transferred"
        )),
        "{}",
        error.message
    );
    assert_eq!(lab.objects(), objects, "T never runs again");
}

/// DD-009 decision 23(a): an authority without the `disposable-v1` marker
/// is a legacy target. Its report says so, with the legacy text unchanged
/// and the legacy verbs as its next step, and its transfer is refused
/// (`transfer_target_not_managed`) before anything is written: no
/// operation, no slot and no twin.
#[test]
fn dd009_a_legacy_target_is_refused_before_anything_is_written() {
    let lab = Lab::new(None);
    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["profile"], "legacy");
    assert!(
        report["next_step"]
            .as_str()
            .unwrap()
            .contains("vlite-server failover report and execute"),
        "{report}"
    );
    let legacy = failover::report_from(
        &AuthorityStore::new(lab.target.clone(), AUTHORITY.into())
            .read()
            .unwrap(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(report["text"], legacy.render().as_str());
    assert_eq!(legacy.render_for(Profile::Legacy), legacy.render());
    assert!(legacy.render().contains("zero replicas"));
    let before = lab.objects();
    let error = lab
        .submit(&request("transfer-1", SEEDED, &report))
        .unwrap_err();
    assert_eq!(
        (error.status, error.code),
        (StatusCode::CONFLICT, "transfer_target_not_managed")
    );
    assert_eq!(lab.objects(), before, "nothing was written");
}

/// DD-009 decision 23(a), condition 1: `(authority_store_id,
/// authority_prefix)` names exactly one authority. A request that names
/// another store, another prefix (two managed authorities in one
/// container, each under its own prefix), or another installation, scope
/// or lineage than the authority it was checked against is refused
/// (`lifecycle_target_mismatch`) with nothing written, from either side.
/// Each authority's own request is accepted.
#[test]
fn dd009_a_transfer_names_exactly_the_authority_it_read() {
    let lab = Lab::managed();
    served(
        &lab.target,
        "authority-b/",
        Some(WriterProfile::DisposableV1),
    );
    let report = lab.report(SEEDED).unwrap();
    type Rebind = fn(&mut Value);
    let rows: [(&str, &str, Rebind); 6] = [
        ("another store", AUTHORITY, |t| {
            t["authority_store_id"] = json!(format!("{STORE}-b"))
        }),
        ("the other prefix's request", AUTHORITY, |t| {
            t["authority_prefix"] = json!("authority-b/")
        }),
        (
            "this prefix's request over the other",
            "authority-b/",
            |_| {},
        ),
        ("another installation", AUTHORITY, |t| {
            t["installation_id"] = json!("installation-b")
        }),
        ("another scope", AUTHORITY, |t| {
            t["scope_id"] = json!("scope-b")
        }),
        ("another lineage", AUTHORITY, |t| {
            t["lineage"] = json!("fedcba9876543210")
        }),
    ];
    let before = lab.objects();
    for (name, prefix, rebind) in rows {
        let mut request = request(name, SEEDED, &report);
        rebind(&mut request["request"]["target"]);
        let error = lab.submit_over(prefix, &request).unwrap_err();
        assert_eq!(error.code, "lifecycle_target_mismatch", "{name}");
        assert_eq!(lab.objects(), before, "{name}: nothing was written");
    }
    let mut other = request("b", SEEDED, &report);
    other["request"]["target"]["authority_prefix"] = json!("authority-b/");
    lab.submit_over("authority-b/", &other).unwrap();
}

/// DD-009 decision 23(a), condition 1: a transfer's work and cancel act
/// only over the authority its target names. Connected to another prefix
/// in the same store (another managed authority) or to another store, each
/// is refused (`lifecycle_target_mismatch`) before anything is written: no
/// claim, no action record, no cancellation, and neither guard moves. Over
/// its own authority the cancel then goes through.
#[test]
fn dd009_work_and_cancel_act_only_over_the_authority_the_transfer_names() {
    let lab = Lab::managed();
    served(
        &lab.target,
        "authority-b/",
        Some(WriterProfile::DisposableV1),
    );
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let status = lab.status(&id);
    type Other = fn(&Arc<Memory>) -> transfer::Authority;
    let others: [(&str, Other); 2] = [
        ("another prefix", |target| {
            transfer::Authority::new(target.clone(), "authority-b/", STORE)
        }),
        ("another store", |target| {
            transfer::Authority::new(
                target.clone(),
                AUTHORITY,
                "https://vlitetarget.blob.core.windows.net/other",
            )
        }),
    ];
    let before = lab.objects();
    for (name, other) in others {
        let error = run_on(
            &lab.control,
            Some(&lab.log()),
            Command::TransferWork {
                operation: id.clone(),
                attempt: "worker-1".into(),
                authority: other(&lab.target),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "lifecycle_target_mismatch", "{name}: work");
        let error = run_on(
            &lab.control,
            None,
            Command::TransferCancel {
                operation: id.clone(),
                request: cancel_request(&status["operation"], "cancel-1"),
                authority: other(&lab.target),
            },
        )
        .unwrap_err();
        assert_eq!(error.code, "lifecycle_target_mismatch", "{name}: cancel");
        assert_eq!(lab.objects(), before, "{name}: nothing was written");
    }
    lab.cancel(&id, "cancel-1").unwrap();
    assert!(matches!(lab.slot(SEEDED), Some(Slot::Released { .. })));
}

/// DD-009 decision 23(a): a request quoting a lifecycle generation the
/// tenant's slot does not come out at (a stale transfer-report) is
/// accepted but reserves nothing: the reservation's compare-and-swap
/// refuses (`lifecycle_target_mismatch`) and leaves the control state and
/// its twin unwritten, and the refusal names the operation. A replay
/// refuses the same way. Cancelling withdraws it, so it can never reserve,
/// and no guard is touched.
#[test]
fn dd009_a_transfer_from_a_stale_report_reserves_nothing_and_withdraws() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let mut request = request("transfer-1", SEEDED, &report);
    request["request"]["target"]["lifecycle_generation"] = json!("2");
    let control = lab.control.raw(CONTROL);
    let error = lab.submit(&request).unwrap_err();
    assert_eq!(error.code, "lifecycle_target_mismatch");
    let id = Operations::operation_id(CLI_ACTOR, "transfer-1");
    assert!(
        error.message.ends_with(&format!(
            "; transfer operation {id} was accepted: read its status"
        )),
        "{}",
        error.message
    );
    assert_eq!(lab.control.raw(CONTROL), control, "no slot and no twin");
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "accepted");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .contains("cancel the transfer to withdraw it"),
        "{status}"
    );
    assert_eq!(status["transfer"]["stage"], "absent");
    let objects = lab.objects();
    let error = lab.submit(&request).unwrap_err();
    assert_eq!(error.code, "lifecycle_target_mismatch");
    assert_eq!(lab.objects(), objects, "a replay writes nothing");
    let cancelled = lab.cancel(&id, "cancel-1").unwrap();
    assert_eq!(cancelled["operation"]["phase"], "cancelled");
    let snapshot = lab.snapshot();
    assert!(snapshot.withdrawn(SEEDED, &id));
    assert_eq!(snapshot.writer_profile(SEEDED), None, "never marked");
    assert_eq!(lab.guard(), None, "no guard was touched");
}

/// DD-009 decision 23 addendum: a seeded install has no twin. Only the
/// transfer's reserve sets it, in the reservation's compare-and-swap, from
/// the marker its own authority read showed; reader dispatch then
/// classifies the tenant managed, and a legacy deletion refuses it.
/// Cancelling keeps the twin, so a legacy directory replacement still
/// refuses with nothing written. The next transfer reserves the next
/// generation and keeps the twin's bytes.
#[test]
fn dd009_only_the_transfer_reserve_sets_the_twin_and_nothing_unsets_it() {
    let lab = Lab::managed();
    assert_eq!(lab.snapshot().writer_profile(SEEDED), None);
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let snapshot = lab.snapshot();
    assert_eq!(
        snapshot.writer_profile(SEEDED),
        Some(WriterProfile::DisposableV1)
    );
    assert!(matches!(
        reader_inputs::classify(&snapshot, SEEDED),
        ReaderClass::Managed
    ));
    assert_eq!(
        snapshot.refuse_managed(SEEDED).unwrap_err().code,
        "lifecycle_managed_tenant"
    );
    let marked = lab.twins();
    lab.cancel(&id, "cancel-1").unwrap();
    assert!(matches!(lab.slot(SEEDED), Some(Slot::Released { .. })));
    assert_eq!(lab.twins(), marked, "cancelling keeps the twin");
    let objects = Objects::new(lab.control.clone(), CONTROL);
    let generation = lab.snapshot().generation();
    let routes = [Route::dedicated_for_test(SEEDED, 1)];
    let error = objects
        .apply(NOW, &Edit::Directory, Some(&routes[..]), None)
        .err()
        .expect("refused");
    assert_eq!(error.code, "lifecycle_managed_tenant");
    assert_eq!(lab.snapshot().generation(), generation, "nothing written");
    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["target"]["lifecycle_generation"], "2");
    assert_eq!(
        report["tenant"],
        json!({"routed": false, "reserved": false})
    );
    lab.reserved(&request("transfer-2", SEEDED, &report));
    assert_eq!(lab.twins(), marked, "the twin's bytes are unchanged");
}

/// DD-009 decision 23 addendum: the work and the cancel of a transfer
/// never write the twin. It is removed raw after the reservation (no
/// transition removes one), so any write would show.
#[test]
fn dd009_work_and_cancel_never_write_the_twin() {
    for verb in ["work", "cancel"] {
        let lab = Lab::managed();
        let report = lab.report(SEEDED).unwrap();
        let id = lab.reserved(&request("transfer-1", SEEDED, &report));
        edit_json(&lab.control, CONTROL, |state| {
            state.as_object_mut().unwrap().remove("writer_profiles");
        });
        match verb {
            "work" => lab.work(&id, "worker-1").map(drop),
            _ => lab.cancel(&id, "cancel-1").map(drop),
        }
        .unwrap();
        assert_eq!(lab.snapshot().writer_profile(SEEDED), None, "{verb}");
    }
}

/// DD-009 decision 23(a): the old writer published after the report, so
/// the report the request acknowledges no longer describes the authority.
/// `work` claims and holds the guard, but its acknowledgement is refused
/// (`transfer_acknowledgement_mismatch`, outcome `blocked`) and T is never
/// dispatched. Cancelling fences the guard, seals and releases the slot,
/// and the old writer keeps serving.
#[test]
fn dd009_a_report_the_authority_outran_is_never_acknowledged() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    store
        .advance_head(&lab.writer, &store.read().unwrap(), head(11))
        .unwrap();
    let moved = lab.record();
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "transfer_acknowledgement_mismatch");
    assert!(
        error.message.ends_with("attempt worker-1, outcome blocked"),
        "{}",
        error.message
    );
    assert_eq!(lab.record(), moved, "no T");
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["stage"], "not_dispatched");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("a work attempt claimed this transfer"),
        "{status}"
    );
    assert_eq!(lab.guard(), Some((State::Held, id.clone())));
    let cancelled = lab.cancel(&id, "cancel-1").unwrap();
    assert_eq!(cancelled["operation"]["phase"], "cancelled");
    assert_eq!(lab.guard(), Some((State::Released, id.clone())));
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Released { operation_id, .. }) if operation_id == id
    ));
    let serving = store.verify_writer(&lab.writer).unwrap();
    store.advance_head(&lab.writer, &serving, head(12)).unwrap();
}

/// DD-009 decision 23(a): once T may have been dispatched, nothing cancels
/// the transfer. Here the dispatch persisted `Reconciling` and then failed
/// a read (outcome `unknown`), so whether T was sent is unknown to anyone
/// reading the journal. The cancel is refused (`transfer_dispatched`)
/// before anything is persisted: no action record, no cancellation
/// request, and the guard stays held (custody kept).
#[test]
fn dd009_a_dispatched_transfer_is_never_cancelled() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let target = lab.target.clone();
    before_dispatch(&lab.control, move || {
        target.fault(Op::Get, guard::OBJECT, Fault::Refuse, 0, 1);
    });
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "lifecycle_guard_unavailable");
    assert!(
        error.message.ends_with("outcome unknown"),
        "{}",
        error.message
    );
    assert_eq!(lab.record().epoch, 1, "T was not sent");
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["stage"], "dispatched");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .contains("do not cancel"),
        "{status}"
    );
    let objects = lab.objects();
    let error = lab.cancel(&id, "cancel-1").unwrap_err();
    assert_eq!(error.code, "transfer_dispatched");
    assert_eq!(lab.objects(), objects, "nothing was persisted");
    assert_eq!(lab.guard(), Some((State::Held, id)));
}

/// DD-009 decision 23(a): a cancel accepted before the dispatch but not
/// finished (its first phase-two read failed) is replayed after the
/// dispatch persisted `Reconciling`. The replay skips the tokens and the
/// pre-persistence check (its action record exists), so the cancel's own
/// first read refuses (`transfer_dispatched`) before cancellation is
/// requested.
#[test]
fn dd009_a_replayed_cancel_reads_the_dispatch_before_requesting_cancellation() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let status = lab.status(&id);
    let cancel = cancel_request(&status["operation"], "cancel-1");
    let command = || Command::TransferCancel {
        operation: id.clone(),
        request: cancel.clone(),
        authority: authority(&lab.target, AUTHORITY),
    };
    lab.control
        .fault(Op::Get, "failover-operations/", Fault::Refuse, 1, 1);
    let error = run_on(&lab.control, None, command()).unwrap_err();
    assert_eq!(error.code, "transfer_indeterminate");
    let target = lab.target.clone();
    before_dispatch(&lab.control, move || {
        target.fault(Op::Get, guard::OBJECT, Fault::Refuse, 0, 1);
    });
    lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
    let error = run_on(&lab.control, None, command()).unwrap_err();
    assert_eq!(error.code, "transfer_dispatched");
    assert!(
        matches!(
            lab.slot(SEEDED),
            Some(Slot::Reserved {
                cancellation_requested: false,
                ..
            })
        ),
        "no cancellation was requested"
    );
    assert_eq!(lab.guard(), Some((State::Held, id)));
}

/// DD-009 decision 23(a), condition 4 (the residual): the dispatch passed
/// its pre-dispatch checks before the cancellation was requested, and
/// persisted `Reconciling` while the cancel fenced the guard, after the
/// cancel's own second read. The seal reads the phase two again and refuses
/// (`transfer_dispatched`): the slot stays held with the cancellation
/// requested and the operation is not sealed. T cannot land: the dispatch's
/// owner check after `Reconciling` refuses on the request
/// (`lifecycle_cancellation_requested`), and so does every later work,
/// whichever attempt. Decision 23(e) settles it. A new cancel is refused
/// with nothing written.
#[test]
fn dd009_a_dispatch_persisted_after_the_cancels_reads_keeps_the_slot_and_t_cannot_land() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (cancel, work) = race(&lab, &id, |release| {
        lab.target.hook(Op::Put, guard::OBJECT, release);
        lab.cancel(&id, "cancel-1")
    });
    assert_eq!(cancel.unwrap_err().code, "transfer_dispatched");
    assert_eq!(work.unwrap_err().code, "lifecycle_cancellation_requested");
    assert_eq!(lab.record().epoch, 1, "T never landed");
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, cancellation_requested: true, .. }) if operation_id == id
    ));
    assert!(lab.deployments().ops.terminal(&id).unwrap().is_none());
    assert_eq!(lab.guard(), Some((State::Released, id.clone())));
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
    for attempt in ["worker-1", "worker-2"] {
        let error = lab.work(&id, attempt).unwrap_err();
        assert_eq!(error.code, "lifecycle_cancellation_requested", "{attempt}");
    }
    assert_eq!(lab.record().epoch, 1, "T never lands");
    let objects = lab.objects();
    assert_eq!(
        lab.cancel(&id, "cancel-2").unwrap_err().code,
        "transfer_dispatched"
    );
    assert_eq!(lab.objects(), objects);
}

/// DD-009 decision 23(a): `Reconciling` persisted while the cancellation
/// was being requested, after the cancel's first read. The cancel's second
/// read refuses (`transfer_dispatched`) before it fences the guard, so the
/// operation keeps custody; the dispatch's owner check refuses on the
/// request and T never lands.
#[test]
fn dd009_a_dispatch_persisted_during_the_cancellation_request_keeps_custody() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (cancel, work) = race(&lab, &id, |release| {
        lab.control.hook(Op::Put, CONTROL, release);
        lab.cancel(&id, "cancel-1")
    });
    assert_eq!(cancel.unwrap_err().code, "transfer_dispatched");
    assert_eq!(work.unwrap_err().code, "lifecycle_cancellation_requested");
    assert_eq!(lab.record().epoch, 1, "T never landed");
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved {
            cancellation_requested: true,
            ..
        })
    ));
    assert_eq!(
        lab.guard(),
        Some((State::Held, id)),
        "the guard is not fenced"
    );
}

/// DD-009 decision 23(a), the second residual: the cancel ran to its seal
/// before the dispatch persisted `Reconciling` (its pre-dispatch checks had
/// passed). The operation is sealed `Cancelled` and its slot released; the
/// dispatch's owner check after `Reconciling` refuses
/// (`lifecycle_slot_not_held`), so the orphaned phase two stays
/// `Reconciling` and T never lands from it. The tenant's next transfer
/// lands, and the ended operation's work is refused.
#[test]
fn dd009_a_cancel_sealed_before_the_dispatch_persisted_leaves_t_unlandable() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let cancelled = Arc::new(Mutex::new(None));
    let (control, target, sealed, operation) = (
        lab.control.clone(),
        lab.target.clone(),
        cancelled.clone(),
        id.clone(),
    );
    before_dispatch(&lab.control, move || {
        *sealed.lock().unwrap() = Some(cancel_on(&control, &target, &operation, "cancel-1"));
    });
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "lifecycle_slot_not_held");
    assert!(
        error.message.ends_with("outcome unknown"),
        "{}",
        error.message
    );
    let cancelled = cancelled.lock().unwrap().take().unwrap().unwrap();
    assert_eq!(cancelled["operation"]["phase"], "cancelled");
    assert_eq!(lab.record().epoch, 1, "T never landed");
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
    assert_eq!(lab.guard(), Some((State::Released, id.clone())));
    let report = lab.report(SEEDED).unwrap();
    let next = lab.reserved(&request("transfer-2", SEEDED, &report));
    lab.work(&next, "worker-2").unwrap();
    assert_eq!(lab.record().epoch, 2);
    assert_eq!(
        lab.work(&id, "worker-1").unwrap_err().code,
        "operation_terminal"
    );
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
}

/// DD-009 decision 23(a): a transfer's work and cancel need its target's
/// coordination store, which only the command line connects. Without it,
/// `work --operation` and `cancel` refuse (`transfer_cli_only`) before
/// anything is persisted, and so does the REST cancel route. That store
/// serves only a transfer: the work of any other operation over it is
/// refused (`operation_request_invalid`).
#[tokio::test]
async fn dd009_a_transfer_acts_only_from_the_command_line_over_its_store() {
    let f = fixture();
    let target = Arc::new(Memory::default());
    served(&target, AUTHORITY, Some(WriterProfile::DisposableV1));
    let run_f = |command: Command| {
        run(
            &f.deployments(),
            &tenants::Store::for_test(Vec::new()),
            None,
            command,
            NOW,
        )
    };
    let report = run_f(Command::TransferReport {
        tenant: ROUTED.into(),
        authority: authority(&target, AUTHORITY),
    })
    .unwrap();
    assert_eq!(report["tenant"], json!({"routed": true, "reserved": false}));
    let submitted = run_f(Command::Transfer {
        tenant: ROUTED.into(),
        request: request("transfer-1", ROUTED, &report)
            .to_string()
            .into_bytes(),
        authority: authority(&target, AUTHORITY),
    })
    .unwrap();
    let operation = submitted["operation"].clone();
    let id = operation["operation_id"].as_str().unwrap().to_owned();
    let before = (dump(&f.memory), dump(&target));
    let (status, body) = f
        .action(&operation, "cancel", "rest-cancel", json!({}))
        .await;
    assert_eq!(
        (status, body["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("transfer_cli_only")),
        "{body}"
    );
    let cancel = Command::Act {
        operation: id.clone(),
        verb: "cancel".into(),
        request: cancel_request(&operation, "cli-cancel"),
    };
    assert_eq!(run_f(cancel).unwrap_err().code, "transfer_cli_only");
    let work = Command::Work {
        operation: Some(id.clone()),
        attempt: "worker-1".into(),
        client_id: None,
    };
    assert_eq!(run_f(work).unwrap_err().code, "transfer_cli_only");
    assert_eq!(
        (dump(&f.memory), dump(&target)),
        before,
        "nothing was persisted"
    );
    let (status, body) = f
        .call(
            "GET",
            &format!("/v1/admin/tenant-deployment-operations/{id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["operation"]["phase"], "reserved");
    let readers = Command::Submit {
        kind: Kind::SetReaders,
        tenant: Some(ROUTED.into()),
        request: json!({"idempotency_key": "readers-1",
            "request": {"kind": "set_readers", "tenant_id": ROUTED, "fleet": {"state": "absent"}}})
        .to_string()
        .into_bytes(),
    };
    let readers = run_f(readers).unwrap()["operation"]["operation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let error = run_f(Command::TransferWork {
        operation: readers,
        attempt: "worker-1".into(),
        authority: authority(&target, AUTHORITY),
    })
    .unwrap_err();
    assert_eq!(error.code, "operation_request_invalid");
}

/// DD-009 decision 23(a): the transfer verbs take the target's store flags
/// only where they act on it, and refuse a missing or partial pair, or a
/// target file that cannot be read, before the admin directory or any
/// store is touched.
#[test]
fn cli_transfer_verbs_take_the_targets_store_only_where_they_act_on_it() {
    let args = |values: &[&str]| {
        values
            .iter()
            .chain(&[
                "--target-file",
                "missing-target.json",
                "--object",
                "control/state.json",
                "--admin-dir",
                "missing-admin",
            ])
            .map(OsString::from)
            .collect::<Vec<_>>()
    };
    let directory = tempfile::tempdir().unwrap();
    let request = directory.path().join("request.json");
    std::fs::write(&request, "{}").unwrap();
    let request = request.to_str().unwrap();
    let rows: [(&[&str], &str); 7] = [
        (
            &["transfer-report", "--tenant", SEEDED],
            "--authority-target-file is required",
        ),
        (
            &["transfer", "--tenant", SEEDED, "--request-file", request],
            "--authority-target-file is required",
        ),
        (
            &[
                "transfer-report",
                "--tenant",
                SEEDED,
                "--authority-shared-key-file",
                "key",
            ],
            "--authority-shared-key-file needs --authority-target-file",
        ),
        (
            &["work", "--authority-target-file", "t.json"],
            "applies only to the work of one transfer (--operation)",
        ),
        (
            &[
                "status",
                "--operation",
                "0",
                "--authority-target-file",
                "t.json",
            ],
            "is not an option of this command",
        ),
        (
            &[
                "create",
                "--request-file",
                "x",
                "--authority-target-file",
                "t.json",
            ],
            "is not an option of this command",
        ),
        (
            &[
                "resume",
                "--operation",
                "0",
                "--request-file",
                "x",
                "--authority-target-file",
                "t.json",
            ],
            "is not an option of this command",
        ),
    ];
    for (refused, detail) in rows {
        let error = tenant_deployment_command(&args(refused)).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments") && error.contains(detail),
            "{refused:?}: {error}"
        );
    }
    let error = tenant_deployment_command(&args(&[
        "cancel",
        "--operation",
        "0",
        "--request-file",
        request,
        "--authority-target-file",
        "missing-authority.json",
    ]))
    .unwrap_err();
    assert!(
        error.starts_with("invalid_target: the authority target file"),
        "{error}"
    );
    assert!(USAGE.contains("| transfer-report --tenant <id> |"));
    assert!(USAGE.contains("| transfer --tenant <id> --request-file <file> |"));
}
