//! DD-009 decision 23(a): the transfer verbs of `vlite-server
//! tenant-deployment` through the CLI core ([`run`]): `transfer-report`,
//! `transfer`, the `work` of a transfer and its `cancel`, each over the
//! target's coordination store ([`transfer::Authority`]), which is kept
//! apart from the control store here as in production.

use std::cell::Cell;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use super::*;
use crate::server::authority::{
    AuthorityError, AuthorityStore, Claim, HeadRef, Phase, Record, WriterProfile,
};
use crate::server::cloud_backup::{self, Sets};
use crate::server::control_state::Edit;
use crate::server::failover::operations::phase_two::lifecycle::suffix::{
    SuffixPending, SuffixResult, contract, driver,
};
use crate::server::failover::{self, Profile};
use crate::server::reader_apply::closure;
use crate::server::tenant_provisioning::seed::{
    Encryption, SeedConfig,
    bootstrap::{self, Publish, PublishReceipt},
};
use crate::server::tenant_provisioning::{
    SuffixOwned, TransferLanded,
    guard::{self, Guards, Refusal, State},
    reader_inputs::{self, ReaderClass},
    suffix_seal::tests as suffix_seal_tests,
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
    served_by(target, prefix, profile, false)
}

/// [`served`], where a `headless` writer claimed E=1 but never published a
/// head: the record has neither head nor base (decision 23(c)).
fn served_by(
    target: &Arc<Memory>,
    prefix: &str,
    profile: Option<WriterProfile>,
    headless: bool,
) -> Claim {
    let store = AuthorityStore::new(target.clone(), prefix.into());
    let created = store
        .create_profiled("installation", "scope", LINEAGE, profile)
        .unwrap();
    let (claim, claimed) = store.claim(&created, 42).unwrap();
    if !headless {
        store.advance_head(&claim, &claimed, head(10)).unwrap();
    }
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
        Self::build(profile, false, None, false)
    }

    /// [`Lab::new`] whose control state lists the seeded tenant (`known`:
    /// a route for it is then valid) and routes it (`route`), and whose
    /// old writer never published a head when `headless`.
    fn build(
        profile: Option<WriterProfile>,
        known: bool,
        route: Option<Route>,
        headless: bool,
    ) -> Self {
        Self::build_over(known, route, |target| {
            served_by(target, AUTHORITY, profile, headless)
        })
    }

    /// [`Lab::build`] whose target store is set up by `authority`, which
    /// returns the claim of the writer it leaves (the old writer).
    fn build_over(
        known: bool,
        route: Option<Route>,
        authority: impl FnOnce(&Arc<Memory>) -> Claim,
    ) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = tenants::Store::load(directory.path()).unwrap();
        if known {
            store
                .create_with_id(None, SEEDED, "seeded", None, "seed")
                .unwrap();
        }
        let credentials = credentials::Store::load(directory.path()).unwrap();
        let control = Arc::new(Memory::default());
        let snapshot = Snapshot::import(&credentials, Some(&store))
            .unwrap()
            .with_directory(route.into_iter().collect());
        Objects::new(control.clone(), CONTROL)
            .create(snapshot, NOW)
            .unwrap();
        let target = Arc::new(Memory::default());
        let writer = authority(&target);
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

    /// [`Lab::managed`] whose control state lists the seeded tenant, never
    /// routed, so its transfer's suffix may publish a route for it (E4).
    fn listed() -> Self {
        Self::build(Some(WriterProfile::DisposableV1), true, None, false)
    }

    /// A managed target whose old writer claimed E=1 but never published a
    /// head, for a never-routed tenant: its transfer is headless.
    fn headless() -> Self {
        Self::build(Some(WriterProfile::DisposableV1), false, None, true)
    }

    /// [`Lab::headless`] whose tenant is routed, so its transfer keeps its
    /// slot all the same.
    fn routed() -> Self {
        Self::build(
            Some(WriterProfile::DisposableV1),
            true,
            Some(Route::dedicated_for_test(SEEDED, 1)),
            true,
        )
    }

    /// The operation's intent, as stored.
    fn intent(&self, operation: &str) -> Intent {
        self.deployments().ops.load(operation).unwrap().intent
    }

    /// The operation's sealed terminal outcome, if any.
    fn terminal(&self, operation: &str) -> Option<TerminalOutcome> {
        self.deployments()
            .ops
            .terminal(operation)
            .unwrap()
            .map(|terminal| terminal.outcome)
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
                request: RequestSource::File(request.to_string().into_bytes()),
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

    /// Submits `request` of another kind for the seeded tenant; the
    /// accepted operation's ID.
    fn submit_kind(&self, kind: Kind, request: &Value) -> String {
        run_on(
            &self.control,
            None,
            Command::Submit {
                kind,
                tenant: Some(SEEDED.into()),
                request: request.to_string().into_bytes(),
            },
        )
        .unwrap()["operation"]["operation_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Reserves the slot for `operation` through the published control
    /// state, as its actuator would (the test fixture, unbound to a plan).
    fn reserve(&self, operation: &str) -> Result<(), ApiError> {
        let deployments = self.deployments();
        super::super::super::reserve(
            &deployments.ops,
            &deployments.objects,
            &self.intent(operation),
            NOW,
        )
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

    /// [`Self::work`] with the transfer's suffix run by `runner` (slice E),
    /// where the command line's runs none ([`transfer::Unqualified`], ruling
    /// D9).
    fn work_by(
        &self,
        operation: &str,
        attempt: &str,
        runner: &dyn transfer::SuffixRunner,
    ) -> Result<Value, ApiError> {
        work_with(
            &self.deployments(),
            Some(&self.log()),
            &super::super::super::worker::Proofs::default(),
            &super::super::super::worker::production_arm(None, None, None),
            Some(operation),
            Some(&authority(&self.target, AUTHORITY)),
            attempt,
            runner,
            NOW,
            &mut Worked::default(),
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

/// Runs `command` through the CLI core over the control store `control`,
/// discarding its stdout lines ([`run_lined`] reads them).
fn run_on(
    control: &Arc<Memory>,
    log: Option<&audit::Log>,
    command: Command,
) -> Result<Value, ApiError> {
    let deployments = Deployments::new(control.clone(), CONTROL, PREFIX);
    run_to(
        &deployments,
        &tenants::Store::for_test(Vec::new()),
        log,
        command,
        NOW,
        &mut std::io::sink(),
    )
}

/// Runs `command` as [`run_on`] does, over `lab`'s stores with its audit
/// log, writing its stdout lines to a buffer: its result and those lines.
fn run_lined(lab: &Lab, command: Command) -> (Result<Value, ApiError>, Vec<String>) {
    let mut out = Vec::new();
    let result = run_to(
        &lab.deployments(),
        &tenants::Store::for_test(Vec::new()),
        Some(&lab.log()),
        command,
        NOW,
        &mut out,
    );
    (result, lines_of(out))
}

/// The lines `out` holds.
fn lines_of(out: Vec<u8>) -> Vec<String> {
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// `line`'s JSON, checked against decision 41 amendment A's grammar
/// (campaign-binding's): printable ASCII, at most 16 KiB, `marker`, one
/// space and the JSON in JCS form, whose `schema` is `marker`.
fn marked(line: &str, marker: &str) -> Value {
    assert!(
        line.len() <= 16 * 1024 && line.bytes().all(|b| b == b' ' || b.is_ascii_graphic()),
        "{line}"
    );
    let json = line
        .strip_prefix(marker)
        .and_then(|rest| rest.strip_prefix(' '))
        .unwrap_or_else(|| panic!("not a {marker} line: {line}"));
    let value: Value = serde_json::from_str(json).unwrap();
    assert_eq!(
        serde_json::to_string(&value).unwrap(),
        json,
        "not JCS: {line}"
    );
    assert_eq!(value["schema"], marker, "{line}");
    value
}

/// A `work` drv line's JSON ([`marked`]).
fn drv_work_line(line: &str) -> Value {
    marked(line, "vlite.dd009-drv-work/1")
}

/// A `transfer-report` line's JSON ([`marked`]).
fn report_line(line: &str) -> Value {
    marked(line, "vlite.dd009-transfer-report/1")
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
            work: TransferWorkSource::Operation {
                operation: operation.into(),
                suffix: None,
            },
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

/// The seed-publish seed ID (`<seed-id>.seed-receipt.json`).
const SEED_ID: &str = "5eed5eed5eed5eed5eed5eed5eed5eed";

/// A seed for the seed-publish facade (DD-009 decision 23(c)) and what its
/// publication needs beside the target's coordination store: the staging
/// directory, the archive's data store and the admitted backup policy.
struct Seed {
    staging: tempfile::TempDir,
    data: Arc<Memory>,
    config: SeedConfig,
    policy: cloud_backup::PolicyCapture,
}

impl Seed {
    fn new() -> Self {
        Self {
            staging: tempfile::tempdir().unwrap(),
            data: Arc::new(Memory::default()),
            config: SeedConfig::new(3, Encryption::None, br#"{"mode":"empty"}"#).unwrap(),
            policy: cloud_backup::fake::policy_capture(),
        }
    }

    /// Runs seed-publish against `target`'s authority, archive sets and
    /// lifecycle guard, all under the target's coordination prefix.
    fn publish(&self, target: &Arc<Memory>) -> Result<PublishReceipt, ApiError> {
        let authority = AuthorityStore::new(target.clone(), AUTHORITY.into());
        let sets = Sets::new(target.clone(), self.data.clone(), false, AUTHORITY.into());
        let guards = Guards::new(target.clone(), AUTHORITY);
        bootstrap::seed_publish(&Publish {
            authority: &authority,
            sets: &sets,
            guards: &guards,
            policy: &self.policy,
            installation: "installation",
            scope: "scope",
            staging: self.staging.path(),
            seed_id: SEED_ID,
            config: &self.config,
        })
    }
}

/// The claim of the writer that last claimed `target`'s authority, as its
/// record names it (`verify_writer` compares the writer and the epoch).
fn claimant(target: &Arc<Memory>) -> Claim {
    let record = AuthorityStore::new(target.clone(), AUTHORITY.into())
        .read()
        .unwrap()
        .record;
    Claim {
        writer_id: record.writer_id.clone().unwrap(),
        epoch: record.epoch,
        revision: record.revision,
    }
}

/// The object names of an operation's records in the control store.
fn terminal_object(operation: &str) -> String {
    format!("{PREFIX}/operations/{operation}/terminal.json")
}

fn journal_object(operation: &str) -> String {
    format!("{PREFIX}/operations/{operation}/journal.json")
}

fn binding_object(operation: &str) -> String {
    format!("{PREFIX}/operations/{operation}/binding.json")
}

/// The record of phase-two operation `phase_two` (`transfer::journal`).
fn phase_two_object(phase_two: &str) -> String {
    format!("{PREFIX}/failover/failover-operations/{phase_two}.json")
}

fn guard_object() -> String {
    format!("{AUTHORITY}{}", guard::OBJECT)
}

/// Runs `fire` once, just before the first write of the target's guard
/// while it stands at `state` (`held`: the handoff; `write_enabled`: the
/// release that ends custody).
fn on_guard_write(target: &Arc<Memory>, state: &'static str, fire: impl FnOnce() + Send + 'static) {
    let memory = target.clone();
    target.hook(Op::Put, guard::OBJECT, move || {
        let at = memory
            .raw(&guard_object())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|guard| guard["state"] == state);
        if at {
            fire();
        } else {
            on_guard_write(&memory, state, fire);
        }
    });
}

/// Fails the next write of `name` in `memory` once `fire` runs.
fn refuse_next_put(memory: &Arc<Memory>, name: String) -> impl FnOnce() + Send + 'static {
    let memory = memory.clone();
    move || memory.fault(Op::Put, &name, Fault::Refuse, 0, 1)
}

/// Runs `fire` once, just before the transfer's phase-two record is written
/// while it stands at `transfer_pending`: the dispatch persisting
/// `Reconciling`, after its pre-dispatch checks passed and before T.
fn before_dispatch(control: &Arc<Memory>, fire: impl FnOnce() + Send + 'static) {
    on_phase_two_write(control, "transfer_pending", |_| fire());
}

/// Runs `fire` once with the transfer's phase-two record bytes, just before
/// that record is written while it stands at `phase` (`reconciling`: T
/// settled, the record about to be sealed `TransferPrepared`).
pub(super) fn on_phase_two_write(
    control: &Arc<Memory>,
    phase: &'static str,
    fire: impl FnOnce(Vec<u8>) + Send + 'static,
) {
    let memory = control.clone();
    control.hook(Op::Put, "failover-operations/", move || {
        let at = memory
            .names()
            .iter()
            .filter(|name| name.contains("failover-operations/"))
            .filter_map(|name| memory.raw(name))
            .find(|bytes| {
                serde_json::from_slice::<Value>(bytes)
                    .is_ok_and(|record| record["status"]["phase"] == phase)
            });
        match at {
            Some(bytes) => fire(bytes),
            None => on_phase_two_write(&memory, phase, fire),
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
/// successor, while no transfer is admitted. T moved a record with a head,
/// so the slot stays held for the suffix (decision 23(f)), which production
/// does not run yet (ruling D9): the work refuses (`qualification_missing`)
/// with nothing claimed, nothing ends, and the seal refuses
/// (`operation_not_terminal`). T is journaled once with its receipt and
/// audited with the refusal, and the status reads it back with the text
/// the operator acknowledged. A retry by the same attempt refuses the same
/// way and writes nothing, a fresh attempt is refused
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

    unqualified(&lab, &id, "worker-1");
    let status = lab.status(&id);
    let transfer = &status["transfer"];
    assert_eq!(transfer["stage"], "landed");
    assert_eq!(transfer["epoch"], 2);
    let receipt = transfer["receipt_digest"].as_str().unwrap().to_owned();
    assert!(
        receipt.len() == 64 && receipt.bytes().all(|b| b.is_ascii_hexdigit()),
        "{receipt}"
    );
    assert_eq!(
        status["operation"]["phase"], "reserved",
        "the slot stays held"
    );
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .ends_with("the transfer stays reserved until its remaining steps complete"),
        "{status}"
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
    assert_eq!(lab.terminal(&id), None);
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
    assert!(journal.suffix.is_none(), "no suffix is claimed (ruling D9)");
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
    assert_eq!(attempt["code"], "qualification_missing");
    assert_eq!(attempt["epoch"], 2);
    assert_eq!(attempt["receipt_digest"], receipt.as_str());
    assert_eq!(attempt["journal_recorded"], true);
    assert_eq!(attempt["ended"], false);

    let objects = lab.objects();
    unqualified(&lab, &id, "worker-1");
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
    let deployments = lab.deployments();
    let error = deployments
        .ops
        .release(&deployments.objects, &lab.intent(&id), NOW)
        .unwrap_err();
    assert_eq!(error.code, "operation_not_terminal", "decision 23(f)");
    assert_eq!(lab.objects(), objects, "T never runs again; nothing ends");
}

/// DD-009 decision 28 (review F1): a headless transfer ends at T. The old
/// writer claimed E=1 but never published a head, and the tenant was never
/// routed. `work` runs steps 1-6 to T (E=2, still with neither head nor
/// base) and the handoff and journals T; the same invocation then seals
/// `Transferred` with the transfer receipt (the SHA-256 of the exact
/// sealed phase-two bytes), ends custody (the guard released, so the
/// successor may still claim) and releases the slot under the sealed
/// terminal's digest. The status renders `succeeded`, and the attempt is
/// audited as ended. A retry by the same attempt or a fresh one is refused
/// (`operation_terminal`) with nothing written: T never runs again. The
/// tenant's next transfer reserves the next generation, binds over the
/// released guard and ends the same way at E=3.
#[test]
fn dd009_a_headless_transfer_ends_at_t_and_frees_the_tenant() {
    let lab = Lab::headless();
    let observed = lab.record();
    assert!(observed.head.is_none() && observed.base.is_none());
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let worked = lab.work(&id, "worker-1").unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    let transfer = &worked["transfer"];
    assert_eq!(transfer["epoch"], 2);
    assert_eq!(transfer["journal_recorded"], true);
    assert_eq!(transfer["ended"], true);
    let receipt = transfer["receipt_digest"].as_str().unwrap().to_owned();
    let phase_two = transfer["phase_two_operation_id"].as_str().unwrap();
    assert_eq!(
        sha256_hex(&lab.control.raw(&phase_two_object(phase_two)).unwrap()),
        receipt,
        "the transfer receipt is the digest of the sealed phase-two bytes"
    );
    assert_eq!(worked["operation"]["phase"], "succeeded", "{worked}");
    assert_eq!(
        worked["operation"]["next_step"],
        "none: the operation ended; the writer authority moved to its next epoch and the successor writer may claim it"
    );
    let landed = lab.record();
    assert_eq!(landed.epoch, 2);
    assert!(landed.head.is_none() && landed.base.is_none() && landed.writer_id.is_none());
    assert_eq!(landed.writer_profile, Some(WriterProfile::DisposableV1));
    assert_eq!(
        lab.terminal(&id),
        Some(TerminalOutcome::Transferred {
            transfer_receipt: receipt.clone()
        })
    );
    assert_eq!(
        lab.guard(),
        Some((State::Released, id.clone())),
        "custody ended"
    );
    assert_eq!(lab.guards().check_write_enable(), Ok(()), "the successor");
    let terminal = sha256_hex(&lab.control.raw(&terminal_object(&id)).unwrap());
    assert!(
        matches!(
            lab.slot(SEEDED),
            Some(Slot::Released { operation_id, terminal_digest })
                if operation_id == id && terminal_digest == terminal
        ),
        "{:?}",
        lab.slot(SEEDED)
    );
    let journal = lab.deployments().ops.journal(&id).unwrap();
    assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
    assert!(journal.closed);
    assert!(
        matches!(journal.steps.as_slice(), [step]
            if step.action.operation == "transfer"
                && step.action.resource == format!("authority:{STORE}/{AUTHORITY}")
                && step.action.request_digest == phase_two
                && step.outcome == StepOutcome::Settled { observed: receipt.clone() }),
        "{:?}",
        journal.steps
    );
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "succeeded");
    assert_eq!(status["operation"]["observed"]["reserved"], false);
    assert_eq!(status["transfer"]["stage"], "landed");
    assert_eq!(status["transfer"]["receipt_digest"], receipt.as_str());
    let attempt = lab
        .log()
        .tail(10)
        .unwrap()
        .into_iter()
        .find(|e| e["event"] == "tenant_deployment_attempt")
        .unwrap();
    assert_eq!(
        (
            &attempt["outcome"],
            &attempt["journal_recorded"],
            &attempt["ended"]
        ),
        (&json!("transferred"), &json!(true), &json!(true))
    );

    let objects = lab.objects();
    for attempt in ["worker-1", "worker-2"] {
        let error = lab.work(&id, attempt).unwrap_err();
        assert_eq!(error.code, "operation_terminal", "{attempt}");
        assert!(
            error.message.ends_with(&format!(
                "; operation {id}, attempt {attempt}, outcome transferred"
            )),
            "{}",
            error.message
        );
    }
    assert_eq!(lab.objects(), objects, "T never runs again");

    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["target"]["lifecycle_generation"], "2");
    let next = lab.reserved(&request("transfer-2", SEEDED, &report));
    let worked = lab.work(&next, "worker-3").unwrap();
    assert_eq!(worked["transfer"]["epoch"], 3, "{worked}");
    assert_eq!(worked["transfer"]["ended"], true);
    assert_eq!(lab.record().epoch, 3);
    assert_eq!(lab.guard(), Some((State::Released, next)));
}

/// Slice E ruling D5 on the headless path: a cancellation requested after
/// T allows only settling, and the slot stays held. Here the request lands
/// (raw) after the handoff's owner check and before its guard write, as a
/// cancel whose reads all preceded the dispatch would. The work hands over
/// and journals T, then does not end: the end needs an uncancelled slot.
/// A later work is refused before it seals anything
/// (`lifecycle_cancellation_requested`, outcome `transferred`), the cancel
/// is refused (`transfer_dispatched`), and the status says the transfer
/// stays reserved until it is settled. The guard stays write-enabled by
/// this operation (the successor may claim), nothing is sealed or released,
/// and T never runs again. Forward recovery is a separate decision.
#[test]
fn dd009_a_cancellation_requested_after_a_headless_t_keeps_the_slot_held() {
    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (control, target) = (lab.control.clone(), lab.target.clone());
    on_phase_two_write(&lab.control, "reconciling", move |_| {
        target.hook(Op::Put, guard::OBJECT, move || {
            edit_json(&control, CONTROL, |state| {
                state["lifecycle"][0]["slot"]["cancellation_requested"] = json!(true)
            })
        });
    });
    let worked = lab.work(&id, "worker-1").unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    assert_eq!(worked["transfer"]["journal_recorded"], true);
    assert_eq!(worked["transfer"]["ended"], false);
    let landed = lab.record();
    assert_eq!(landed.epoch, 2);
    assert!(landed.head.is_none() && landed.base.is_none());
    let unended = |lab: &Lab| {
        assert_eq!(lab.terminal(&id), None, "nothing sealed");
        assert!(
            matches!(
                lab.slot(SEEDED),
                Some(Slot::Reserved { operation_id, cancellation_requested: true, .. })
                    if operation_id == id
            ),
            "{:?}",
            lab.slot(SEEDED)
        );
        assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    };
    unended(&lab);
    let objects = lab.objects();
    for attempt in ["worker-1", "worker-2"] {
        let error = lab.work(&id, attempt).unwrap_err();
        assert_eq!(error.code, "lifecycle_cancellation_requested", "{attempt}");
        assert!(
            error.message.ends_with(&format!(
                "; operation {id}, attempt {attempt}, outcome transferred"
            )),
            "{}",
            error.message
        );
    }
    let error = lab.cancel(&id, "cancel-1").unwrap_err();
    assert_eq!(error.code, "transfer_dispatched");
    assert_eq!(lab.objects(), objects, "T never runs again; nothing ends");
    unended(&lab);
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "cancelling");
    assert_eq!(
        status["operation"]["next_step"],
        "T was dispatched before the cancellation took effect, so this transfer cannot be cancelled (nothing goes back past T); it stays reserved until its transfer is settled"
    );
    assert_eq!(status["transfer"]["stage"], "landed");
}

/// Review ac151bd1 test 5 (in process): after the handoff, the successor's
/// real claim of the transferred record (E=2) succeeds once, and the old
/// writer is fenced. Writes are enabled for the successor; a competing
/// claim of the same version is refused; the old claim no longer verifies;
/// and the old writer's head compare-and-swap on the version it last read
/// is refused, with nothing written.
#[test]
fn dd009_after_the_handoff_one_successor_claims_and_the_old_writer_is_fenced() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    let old = store.read().unwrap();
    unqualified(&lab, &id, "worker-1");
    assert_eq!(lab.guards().check_write_enable(), Ok(()));
    let landed = store.read().unwrap();
    assert_eq!((landed.record.epoch, &landed.record.writer_id), (2, &None));
    let (successor, claimed) = store.claim(&landed, 43).unwrap();
    assert_eq!(claimed.record.epoch, 2);
    assert!(
        store.claim(&landed, 44).is_err(),
        "a competing claim of the same version"
    );
    assert!(
        matches!(
            store.verify_writer(&lab.writer),
            Err(AuthorityError::Fenced { .. })
        ),
        "the old claim"
    );
    assert!(
        store.advance_head(&lab.writer, &old, head(11)).is_err(),
        "the old writer's head on the version it last read"
    );
    assert_eq!(store.read().unwrap(), claimed, "nothing written");
    assert_eq!(store.verify_writer(&successor).unwrap(), claimed);
}

/// Review ac151bd1 test 4: one transfer through the production pieces
/// together: the published control-state slot (`ControlSlots`), the
/// request persisted with its binding, the authority adapter and the
/// handoff. Unedited, the work lands T and hands over (writes enabled).
/// Each other row edits the published slot or the persisted binding raw
/// first, and the work is refused before anything is written (no T, no
/// guard, no phase two): a successor lifecycle generation or another
/// request digest on the slot no longer matches the binding
/// (`lifecycle_slot_unavailable`); another prefix in the binding is not
/// the request's target (`lifecycle_target_mismatch`); and a slot naming
/// another operation is not this one's (`lifecycle_slot_foreign`).
#[test]
fn dd009_the_slot_binding_adapter_and_handoff_agree_on_one_transfer() {
    type Edit = fn(&Lab, &str);
    let rows: [(&str, Edit, Option<&str>); 5] = [
        ("unedited", |_, _| {}, None),
        (
            "a successor generation",
            |lab, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["generation"] = json!(2)
                })
            },
            Some("lifecycle_slot_unavailable"),
        ),
        (
            "another request digest",
            |lab, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["slot"]["request_digest"] = json!("d".repeat(64))
                })
            },
            Some("lifecycle_slot_unavailable"),
        ),
        (
            "another prefix",
            |lab, id| {
                edit_json(&lab.control, &binding_object(id), |binding| {
                    binding["target"]["authority_prefix"] = json!("other/")
                })
            },
            Some("lifecycle_target_mismatch"),
        ),
        (
            "another operation",
            |lab, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["slot"]["operation_id"] = json!("f".repeat(32))
                })
            },
            Some("lifecycle_slot_foreign"),
        ),
    ];
    for (name, edit, refused) in rows {
        let lab = Lab::managed();
        let report = lab.report(SEEDED).unwrap();
        let id = lab.reserved(&request("transfer-1", SEEDED, &report));
        edit(&lab, &id);
        let before = lab.record();
        match (lab.work(&id, "worker-1"), refused) {
            (Err(error), None) => {
                assert_eq!(
                    error.code, "qualification_missing",
                    "{name}: {}",
                    error.message
                );
                assert_eq!(lab.record().epoch, 2, "{name}: T landed");
                assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
            }
            (Err(error), Some(code)) => {
                assert_eq!(error.code, code, "{name}: {}", error.message);
                assert_eq!(lab.record(), before, "{name}: no T");
                assert_eq!(lab.guard(), None, "{name}: no guard");
                assert_eq!(lab.status(&id)["transfer"]["stage"], "absent", "{name}");
            }
            (other, _) => panic!("{name}: {other:?}"),
        }
    }
}

/// Review ac151bd1 test 6: a transfer competes for the tenant's lifecycle
/// slot through the one published control state, against a reader change
/// and a retirement of the routed tenant, in both orders. Whichever
/// reserves first holds the slot and the other is refused
/// (`lifecycle_reserved`). A refused reader change or retirement writes
/// nothing, and the transfer holding the slot still lands T with the route
/// untouched. A refused transfer stays accepted and unreserved: it binds
/// no target, marks no twin and writes nothing to the target's store. When
/// both reserve at once (the other's reservation lands between the
/// transfer's read and its compare-and-swap), exactly one holds the slot.
/// A second transfer of a tenant one already holds is refused the same
/// way.
#[test]
fn dd009_a_transfer_competes_for_the_slot_with_a_reader_change_and_a_retirement() {
    let route = Route::dedicated_for_test(SEEDED, 1);
    let fresh = || {
        Lab::build(
            Some(WriterProfile::DisposableV1),
            true,
            Some(route.clone()),
            false,
        )
    };
    let competitors = [
        (
            Kind::SetReaders,
            json!({"idempotency_key": "readers-1", "request": {"kind": "set_readers",
                "tenant_id": SEEDED, "fleet": {"state": "absent"}}}),
        ),
        (
            Kind::Retire,
            json!({"idempotency_key": "retire-1", "request": {"kind": "retire",
                "tenant_id": SEEDED, "expected_receipt": "a".repeat(64), "reason": "test",
                "data_disposition": "retain"}}),
        ),
    ];
    let holder = |lab: &Lab| match lab.slot(SEEDED) {
        Some(Slot::Reserved { operation_id, .. }) => operation_id,
        other => panic!("{other:?}"),
    };
    // The refused transfer `id`: accepted and unreserved, with no binding,
    // no twin and nothing written to the target's store.
    let unbound = |lab: &Lab, error: ApiError, targets: &[(String, Vec<u8>)]| {
        assert_eq!(error.code, "lifecycle_reserved", "{}", error.message);
        let id = error
            .message
            .split("transfer operation ")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            .unwrap()
            .to_owned();
        assert_eq!(lab.status(&id)["operation"]["phase"], "accepted");
        assert_eq!(lab.control.raw(&binding_object(&id)), None);
        assert_eq!(lab.snapshot().writer_profile(SEEDED), None);
        assert_eq!(dump(&lab.target), targets);
    };
    for (kind, competing) in competitors {
        // The transfer first.
        let lab = fresh();
        let report = lab.report(SEEDED).unwrap();
        let transfer = lab.reserved(&request("transfer-1", SEEDED, &report));
        let other = lab.submit_kind(kind, &competing);
        let before = lab.objects();
        assert_eq!(lab.reserve(&other).unwrap_err().code, "lifecycle_reserved");
        assert_eq!(lab.objects(), before, "{kind:?}: nothing written");
        unqualified(&lab, &transfer, "worker-1");
        assert_eq!(lab.status(&transfer)["transfer"]["epoch"], 2);
        assert_eq!(holder(&lab), transfer);
        assert_eq!(lab.snapshot().record_for(SEEDED), Some(&route));

        // The other first.
        let lab = fresh();
        let report = lab.report(SEEDED).unwrap();
        let other = lab.submit_kind(kind, &competing);
        lab.reserve(&other).unwrap();
        let targets = dump(&lab.target);
        let error = lab
            .submit(&request("transfer-1", SEEDED, &report))
            .unwrap_err();
        unbound(&lab, error, &targets);
        assert_eq!(holder(&lab), other, "{kind:?}");

        // Both at once: the other reserves between the transfer's read and
        // its compare-and-swap.
        let lab = fresh();
        let report = lab.report(SEEDED).unwrap();
        let other = lab.submit_kind(kind, &competing);
        let (control, racing) = (lab.control.clone(), lab.intent(&other));
        lab.control.hook(Op::Put, CONTROL, move || {
            let deployments = Deployments::new(control, CONTROL, PREFIX);
            super::super::super::reserve(&deployments.ops, &deployments.objects, &racing, NOW)
                .unwrap();
        });
        let targets = dump(&lab.target);
        let error = lab
            .submit(&request("transfer-1", SEEDED, &report))
            .unwrap_err();
        unbound(&lab, error, &targets);
        assert_eq!(holder(&lab), other, "{kind:?}");
    }
    let lab = fresh();
    let report = lab.report(SEEDED).unwrap();
    let first = lab.reserved(&request("transfer-1", SEEDED, &report));
    let targets = dump(&lab.target);
    let report = lab.report(SEEDED).unwrap();
    let error = lab
        .submit(&request("transfer-2", SEEDED, &report))
        .unwrap_err();
    assert_eq!(error.code, "lifecycle_reserved", "{}", error.message);
    assert_eq!(dump(&lab.target), targets);
    assert_eq!(holder(&lab), first);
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
                work: TransferWorkSource::Operation {
                    operation: id.clone(),
                    suffix: None,
                },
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
            "work" => unqualified(&lab, &id, "worker-1"),
            _ => drop(lab.cancel(&id, "cancel-1").unwrap()),
        }
        assert_eq!(lab.snapshot().writer_profile(SEEDED), None, "{verb}");
    }
}

/// DD-009 decision 23(a): the old writer published after the report, so
/// the report the request acknowledges no longer describes the authority.
/// `work` claims and holds the guard, but its acknowledgement is refused
/// (`transfer_acknowledgement_mismatch`, outcome `blocked`: the attempt
/// that refused is the claimant, so no T can follow) and T is never
/// dispatched. Cancelling fences the guard, seals and releases the slot,
/// and the old writer keeps serving. A later work by another attempt is
/// refused (`operation_terminal`), still `blocked`: the operation is sealed
/// cancelled (review 69104bc4 F2).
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
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "operation_terminal");
    assert!(
        error.message.ends_with("attempt worker-2, outcome blocked"),
        "{}",
        error.message
    );
    let serving = store.verify_writer(&lab.writer).unwrap();
    store.advance_head(&lab.writer, &serving, head(12)).unwrap();
}

/// Review 69104bc4 F2: a work that lost the claim never reports `blocked`
/// while the claimant may still send T. The claimant pauses just before
/// its dispatch persists `Reconciling`; meanwhile another attempt is
/// refused (`actuator_fence_unproven`) and samples the phase two showing
/// no dispatch. That sample proves nothing, so it reports `unknown` (exit
/// 1), audited as such. The claimant then lands T at E=2.
#[test]
fn dd009_a_work_that_lost_the_claim_reports_unknown_while_the_claimant_may_send_t() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let ((stage, error), owner) = race(&lab, &id, |release| {
        let stage = lab.status(&id)["transfer"]["stage"].clone();
        let error = lab.work(&id, "worker-2").unwrap_err();
        release();
        (stage, error)
    });
    assert_eq!(stage, "not_dispatched");
    assert_eq!(error.code, "actuator_fence_unproven");
    assert!(
        error.message.ends_with("attempt worker-2, outcome unknown"),
        "{}",
        error.message
    );
    let attempt = lab
        .log()
        .tail(10)
        .unwrap()
        .into_iter()
        .find(|e| e["event"] == "tenant_deployment_attempt" && e["attempt"] == "worker-2")
        .unwrap();
    assert_eq!(attempt["outcome"], "unknown");
    let owner = owner.unwrap_err();
    assert_eq!(owner.code, "qualification_missing", "{}", owner.message);
    assert!(
        owner
            .message
            .ends_with("attempt worker-1, outcome transferred"),
        "{}",
        owner.message
    );
    assert_eq!(
        lab.record().epoch,
        2,
        "the claimant sent T after the sample"
    );
}

/// Review 69104bc4 F2, before the phase two exists: the claimant pauses
/// just before it creates its phase-two record (claimed, guard held). The
/// other attempt is refused (`actuator_fence_unproven`) and reads no phase
/// two at all, which proves nothing either: `unknown`. The claimant then
/// lands T.
#[test]
fn dd009_a_work_that_lost_the_claim_before_its_phase_two_existed_reports_unknown() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (paused, on_pause) = mpsc::channel();
    let (go, on_go) = mpsc::channel::<()>();
    lab.control.hook(Op::Put, "failover-operations/", move || {
        paused.send(()).unwrap();
        on_go.recv_timeout(WAIT).expect("released");
    });
    std::thread::scope(|scope| {
        // Owned here, so a failed assertion drops it and the paused
        // claimant fails at once instead of waiting out `WAIT`.
        let go = go;
        let (control, target, operation) = (lab.control.clone(), lab.target.clone(), id.clone());
        let owner = scope.spawn(move || work_on(&control, &target, None, &operation, "worker-1"));
        on_pause
            .recv_timeout(WAIT)
            .expect("the claimant reached its phase two");
        assert_eq!(lab.status(&id)["transfer"]["stage"], "absent");
        let error = lab.work(&id, "worker-2").unwrap_err();
        assert_eq!(error.code, "actuator_fence_unproven");
        assert!(
            error.message.ends_with("attempt worker-2, outcome unknown"),
            "{}",
            error.message
        );
        go.send(()).unwrap();
        let owner = owner.join().unwrap().unwrap_err();
        assert_eq!(owner.code, "qualification_missing", "{}", owner.message);
        assert!(
            owner
                .message
                .ends_with("attempt worker-1, outcome transferred"),
            "{}",
            owner.message
        );
    });
    assert_eq!(lab.record().epoch, 2);
}

/// Review 69104bc4 F2: where T stands after a transfer's work that did not
/// land it. `blocked` needs a phase two showing no dispatch and proof that
/// no T can follow; one showing no dispatch without that proof, a
/// dispatched one or an unreadable one is `unknown`, and a landed one
/// `transferred`.
#[test]
fn dd009_a_work_reports_blocked_only_when_no_t_can_follow() {
    let record = Lab::managed().record();
    let landed = || {
        Ok(Stage::Landed {
            epoch: 2,
            receipt: "e".repeat(64),
            headless: false,
            record: Box::new(record.clone()),
        })
    };
    let rows: [(&str, Result<Stage, ApiError>, bool, &str); 8] = [
        ("absent, proven", Ok(Stage::Absent), true, "blocked"),
        (
            "not dispatched, proven",
            Ok(Stage::NotDispatched),
            true,
            "blocked",
        ),
        ("absent, unproven", Ok(Stage::Absent), false, "unknown"),
        (
            "not dispatched, unproven",
            Ok(Stage::NotDispatched),
            false,
            "unknown",
        ),
        ("dispatched", Ok(Stage::Dispatched), true, "unknown"),
        ("unreadable", Err(state_invalid()), true, "unknown"),
        ("landed", landed(), false, "transferred"),
        ("landed, proven", landed(), true, "transferred"),
    ];
    for (name, stage, proven, outcome) in rows {
        assert_eq!(outcome_of(stage, || proven), outcome, "{name}");
    }
}

/// Review ac151bd1 test 1: `work` acknowledges with the request's own
/// acknowledgement, never one it reads again. Each row changes one field of
/// an otherwise valid acknowledgement (another report ID, epoch or
/// revision) while the authority stays as reported: the transfer is
/// accepted and reserved, but its work is refused
/// (`transfer_acknowledgement_mismatch`, `blocked`) with T not sent. A
/// fresh report still describes the authority as reported, and a retry by
/// the same attempt is refused the same way: nothing re-acknowledges it.
#[test]
fn dd009_work_acknowledges_with_the_requests_acknowledgement_only() {
    type Change = fn(&mut Value);
    let rows: [(&str, Change); 3] = [
        ("another report", |ack| {
            ack["report_id"] = json!("b".repeat(64))
        }),
        ("another epoch", |ack| ack["expected_epoch"] = json!("2")),
        ("another revision", |ack| {
            ack["expected_revision"] = json!("c".repeat(32))
        }),
    ];
    for (name, change) in rows {
        let lab = Lab::managed();
        let report = lab.report(SEEDED).unwrap();
        let mut request = request("transfer-1", SEEDED, &report);
        change(&mut request["request"]["acknowledgement"]);
        let id = lab.reserved(&request);
        let before = lab.record();
        for _ in 0..2 {
            let error = lab.work(&id, "worker-1").unwrap_err();
            assert_eq!(error.code, "transfer_acknowledgement_mismatch", "{name}");
            assert!(
                error.message.ends_with("attempt worker-1, outcome blocked"),
                "{name}: {}",
                error.message
            );
            assert_eq!(lab.record(), before, "{name}: no T");
            assert_eq!(
                lab.report(SEEDED).unwrap()["report"],
                report["report"],
                "{name}: the authority is still as reported"
            );
        }
    }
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
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["stage"], "dispatched");
    assert_eq!(status["operation"]["phase"], "cancelling");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("T was dispatched before the cancellation took effect"),
        "{status}"
    );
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
    unqualified(&lab, &next, "worker-2");
    assert_eq!(lab.record().epoch, 2);
    assert_eq!(
        lab.work(&id, "worker-1").unwrap_err().code,
        "operation_terminal"
    );
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
}

/// DD-009 decision 28(e): a routed tenant's transfer keeps its slot even
/// when headless (its old writer never published a head). Its work runs to
/// T and the handoff and journals T, but ends nothing: the slot stays held
/// for the suffix (slice E), which production does not run yet (ruling D9:
/// `qualification_missing`), nothing is sealed, and the guard stays
/// write-enabled for the successor while no transfer is admitted. The
/// status says the transfer stays reserved. A retry by the same attempt
/// refuses the same way and writes nothing, a fresh attempt is refused
/// (`actuator_fence_unproven`), and the seal refuses
/// (`operation_not_terminal`) with nothing written.
#[test]
fn dd009_a_routed_tenants_transfer_keeps_its_slot_for_the_suffix() {
    let lab = Lab::routed();
    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["tenant"], json!({"routed": true, "reserved": false}));
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    unqualified(&lab, &id, "worker-1");
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["epoch"], 2);
    assert_eq!(
        status["operation"]["phase"], "reserved",
        "the slot stays held"
    );
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .ends_with("the transfer stays reserved until its remaining steps complete"),
        "{status}"
    );
    assert_eq!(lab.record().epoch, 2);
    assert_eq!(lab.terminal(&id), None);
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    assert_eq!(lab.guards().check_write_enable(), Ok(()), "the successor");
    assert_eq!(lab.guards().check_transfer(), Err(Refusal::Reserved));
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, .. }) if operation_id == id
    ));
    let objects = lab.objects();
    unqualified(&lab, &id, "worker-1");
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
    let deployments = lab.deployments();
    let error = deployments
        .ops
        .release(&deployments.objects, &lab.intent(&id), NOW)
        .unwrap_err();
    assert_eq!(error.code, "operation_not_terminal");
    assert_eq!(lab.objects(), objects, "T never runs again; nothing ends");
}

/// DD-009 decision 28, the post-T residual: a headless transfer's T
/// landed, but the write that records it in the operation journal is
/// refused after the handoff. The work refuses (exit 1), saying T landed
/// unrecorded: T stays landed, the slot stays held, nothing is sealed, and
/// the guard stays write-enabled for the successor. Only the attempt that
/// sent T can record it, so a later work by a fresh attempt cannot end the
/// transfer: it is refused (`actuator_fence_unproven`) with nothing
/// written. The status shows T landed and unrecorded; decision 23(e)'s
/// resume settles it.
#[test]
fn dd009_t_landed_but_unrecorded_keeps_the_slot_held() {
    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    on_guard_write(
        &lab.target,
        "held",
        refuse_next_put(&lab.control, journal_object(&id)),
    );
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "operation_store_unavailable");
    assert!(
        error.message.ends_with(&format!(
            "; T landed but is not recorded in this operation's journal, so the transfer stays reserved; operation {id}, attempt worker-1, outcome transferred"
        )),
        "{}",
        error.message
    );
    assert_eq!(lab.record().epoch, 2, "T stays landed");
    assert!(lab.deployments().ops.journal(&id).unwrap().steps.is_empty());
    assert_eq!(lab.terminal(&id), None);
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, .. }) if operation_id == id
    ));
    let attempt = lab
        .log()
        .tail(10)
        .unwrap()
        .into_iter()
        .find(|e| e["event"] == "tenant_deployment_attempt")
        .unwrap();
    assert_eq!(
        (
            &attempt["outcome"],
            &attempt["journal_recorded"],
            &attempt["ended"]
        ),
        (&json!("transferred"), &json!(false), &json!(false))
    );
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "reserved");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("T landed, but the work attempt that sent it ended before recording it"),
        "{status}"
    );
    let objects = lab.objects();
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven");
    assert_eq!(lab.objects(), objects, "nothing is written");
}

/// DD-009 decision 28: the end of a headless transfer runs the seal, the
/// guard release and the slot release, in that order. Each row refuses one
/// of them once. The work refuses (exit 1); T stays landed and journaled
/// and the slot stays held, with every step before the refused one done
/// and none after it: a refused seal leaves the guard write-enabled (never
/// released before the seal), a refused guard release leaves the slot held
/// (never released before the guard). A later work by a fresh attempt
/// finishes the end with no claim and no T: the operation's journal and
/// fence mark and the authority record are unchanged, and the operation is
/// sealed `Transferred` with its guard and slot released.
#[test]
fn dd009_an_interrupted_end_is_finished_by_any_later_work_with_no_claim_and_no_t() {
    type Arm = fn(&Lab, &str);
    let rows: [(&str, Arm, State, bool, &str); 3] = [
        (
            "the seal",
            |lab, id| {
                lab.control
                    .fault(Op::Put, &terminal_object(id), Fault::Refuse, 0, 1)
            },
            State::WriteEnabled,
            false,
            "T landed: run tenant-deployment work --operation",
        ),
        (
            "the guard release",
            |lab, _| {
                on_guard_write(
                    &lab.target,
                    "write_enabled",
                    refuse_next_put(&lab.target, guard_object()),
                )
            },
            State::WriteEnabled,
            true,
            "T landed and the transfer is sealed, but its reservation is not released yet",
        ),
        (
            "the slot release",
            |lab, _| lab.control.fault(Op::Put, CONTROL, Fault::Refuse, 0, 1),
            State::Released,
            true,
            "T landed and the transfer is sealed, but its reservation is not released yet",
        ),
    ];
    for (name, arm, guard, sealed, next_step) in rows {
        let lab = Lab::headless();
        let report = lab.report(SEEDED).unwrap();
        let id = lab.reserved(&request("transfer-1", SEEDED, &report));
        arm(&lab, &id);
        let error = lab.work(&id, "worker-1").unwrap_err();
        assert!(
            error
                .message
                .contains("; T landed and is recorded, but the transfer did not end; operation"),
            "{name}: {}",
            error.message
        );
        assert_eq!(lab.record().epoch, 2, "{name}");
        assert_eq!(lab.guard(), Some((guard, id.clone())), "{name}");
        assert_eq!(lab.terminal(&id).is_some(), sealed, "{name}");
        assert!(
            matches!(lab.slot(SEEDED), Some(Slot::Reserved { .. })),
            "{name}: the slot stays held"
        );
        let status = lab.status(&id);
        assert!(
            status["operation"]["next_step"]
                .as_str()
                .unwrap()
                .starts_with(next_step),
            "{name}: {status}"
        );
        let fence = format!("{PREFIX}/operations/{id}/fence.json");
        let kept = (
            lab.control.raw(&journal_object(&id)),
            lab.control.raw(&fence),
            lab.record(),
        );
        let finished = lab.work(&id, "worker-2").unwrap();
        assert_eq!(finished["outcome"], "transferred", "{name}: {finished}");
        assert_eq!(finished["transfer"]["epoch"], 2, "{name}");
        assert_eq!(finished["transfer"]["ended"], true, "{name}");
        assert_eq!(finished["operation"]["phase"], "succeeded", "{name}");
        assert_eq!(
            (
                lab.control.raw(&journal_object(&id)),
                lab.control.raw(&fence),
                lab.record()
            ),
            kept,
            "{name}: no claim and no T"
        );
        assert!(
            matches!(lab.terminal(&id), Some(TerminalOutcome::Transferred { .. })),
            "{name}"
        );
        assert_eq!(lab.guard(), Some((State::Released, id.clone())), "{name}");
        assert!(
            matches!(lab.slot(SEEDED), Some(Slot::Released { operation_id, .. }) if operation_id == id),
            "{name}"
        );
    }
}

/// DD-009 decision 28: the end releases only its own operation's guard.
/// Another operation holds the target's guard (written raw) when a later
/// work ends an interrupted headless transfer: the seal goes through, but
/// the guard release refuses (`lifecycle_guard_held`), the other
/// operation's guard is untouched and the slot stays held.
#[test]
fn dd009_the_end_never_releases_a_guard_another_operation_holds() {
    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    lab.control
        .fault(Op::Put, &terminal_object(&id), Fault::Refuse, 0, 1);
    lab.work(&id, "worker-1").unwrap_err();
    edit_json(&lab.target, &guard_object(), |guard| {
        guard["operation_id"] = json!("f".repeat(32));
        guard["state"] = json!("held");
    });
    let held = lab.target.raw(&guard_object());
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "lifecycle_guard_held");
    assert_eq!(
        lab.target.raw(&guard_object()),
        held,
        "the other operation's guard is untouched"
    );
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, .. }) if operation_id == id
    ));
}

/// The lab, a headless transfer of the seeded tenant (which its control
/// state lists, so a raw route for it is valid) whose T landed and is
/// sealed `Transferred` with its slot release refused: its guard is
/// released and its slot still held. Returns the operation ID and the bytes
/// of its phase-two record before it was sealed (`reconciling`: T
/// dispatched and not yet recorded as landed).
fn sealed_with_the_slot_held() -> (Lab, String, Vec<u8>) {
    let lab = Lab::build(Some(WriterProfile::DisposableV1), true, None, true);
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (sent, unsealed) = mpsc::channel();
    on_phase_two_write(&lab.control, "reconciling", move |bytes| {
        sent.send(bytes).unwrap()
    });
    lab.control.fault(Op::Put, CONTROL, Fault::Refuse, 0, 1);
    lab.work(&id, "worker-1").unwrap_err();
    assert!(matches!(
        lab.terminal(&id),
        Some(TerminalOutcome::Transferred { .. })
    ));
    assert!(matches!(lab.slot(SEEDED), Some(Slot::Reserved { .. })));
    (lab, id, unsealed.try_recv().unwrap())
}

/// The object name of transfer `id`'s phase-two record, from its status.
fn phase_two_of(lab: &Lab, id: &str) -> String {
    phase_two_object(
        lab.status(id)["transfer"]["phase_two_operation_id"]
            .as_str()
            .unwrap(),
    )
}

/// Rewrites object `name` raw with the same JSON content, pretty-printed:
/// a phase-two record stays valid, but its digest changes.
fn reformat(memory: &Memory, name: &str) {
    let record: Value = serde_json::from_slice(&memory.raw(name).unwrap()).unwrap();
    memory.set_raw(name, &serde_json::to_vec_pretty(&record).unwrap());
}

/// DD-009 decision 28(a) (review tests 7 and F1): a `Transferred` release
/// reads T again and must match the slot. Each row edits the control
/// state, the sealed terminal or the sealed phase-two record raw after the
/// seal, and the release is refused with nothing written: a routed tenant,
/// a route receipt on the slot, a cancellation requested, another kind, a
/// successor lifecycle generation, a foreign transfer receipt sealed in
/// the terminal, phase-two bytes other than the ones the terminal sealed
/// (the release digests the record it reads now), the phase-two record
/// restored to before it was sealed or deleted (each
/// `operation_terminal_conflict`), or that record malformed
/// (`transfer_refused`). The unedited release goes through.
#[test]
fn dd009_headless_transfer_releases_only_exact_transferprepared_bytes() {
    type Edit = fn(&Lab, &str, &[u8]);
    const CONFLICT: &str = "operation_terminal_conflict";
    let rows: [(&str, Edit, &str); 11] = [
        ("unedited", |_, _, _| {}, ""),
        (
            "a routed tenant",
            |lab, _, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["directory"] = json!([Route::dedicated_for_test(SEEDED, 1)]);
                })
            },
            CONFLICT,
        ),
        (
            "a route receipt",
            |lab, id, _| {
                let route = Route::dedicated_for_test(SEEDED, 1);
                let digest = crate::server::control_state::route_digest(&route);
                let operation = id.to_owned();
                edit_json(&lab.control, CONTROL, move |state| {
                    let generation = state["generation"].clone();
                    let slot = &mut state["lifecycle"][0]["slot"];
                    slot["receipt"] = json!({
                        "operation_id": operation,
                        "request_digest": slot["request_digest"].clone(),
                        "generation": generation,
                        "route_digest": digest,
                        "lineage": route.lineage,
                        "epoch": 1,
                        "proof_digest": "d".repeat(64),
                    });
                    state["directory"] = json!([route]);
                })
            },
            CONFLICT,
        ),
        (
            "a cancellation requested",
            |lab, _, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["slot"]["cancellation_requested"] = json!(true);
                })
            },
            CONFLICT,
        ),
        (
            "another kind",
            |lab, _, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["slot"]["kind"] = json!("retire");
                })
            },
            CONFLICT,
        ),
        (
            "a successor generation",
            |lab, _, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["generation"] = json!(2);
                })
            },
            CONFLICT,
        ),
        (
            "a foreign receipt",
            |lab, id, _| {
                edit_json(&lab.control, &terminal_object(id), |terminal| {
                    terminal["outcome"]["transfer_receipt"] = json!("e".repeat(64));
                })
            },
            CONFLICT,
        ),
        (
            "other phase-two bytes",
            |lab, id, _| reformat(&lab.control, &phase_two_of(lab, id)),
            CONFLICT,
        ),
        (
            "an unsealed phase two",
            |lab, id, unsealed| lab.control.set_raw(&phase_two_of(lab, id), unsealed),
            CONFLICT,
        ),
        (
            "a deleted phase two",
            |lab, id, _| lab.control.remove(&phase_two_of(lab, id)),
            CONFLICT,
        ),
        (
            "a malformed phase two",
            |lab, id, _| lab.control.set_raw(&phase_two_of(lab, id), b"{\"status\":"),
            "transfer_refused",
        ),
    ];
    for (name, edit, code) in rows {
        let (lab, id, unsealed) = sealed_with_the_slot_held();
        edit(&lab, &id, &unsealed);
        let before = lab.objects();
        let deployments = lab.deployments();
        let released = deployments
            .ops
            .release(&deployments.objects, &lab.intent(&id), NOW);
        if name == "unedited" {
            released.unwrap();
            assert!(
                matches!(lab.slot(SEEDED), Some(Slot::Released { .. })),
                "{name}"
            );
            continue;
        }
        assert_eq!(released.unwrap_err().code, code, "{name}");
        assert_eq!(lab.objects(), before, "{name}: nothing is written");
        assert!(
            matches!(lab.slot(SEEDED), Some(Slot::Reserved { operation_id, .. }) if operation_id == id),
            "{name}: the slot stays held"
        );
    }
}

/// DD-009 decision 28(a): the release reads T on every compare-and-swap
/// attempt, never once per call. Its first attempt loses to a concurrent
/// control-state write while the sealed phase-two record changes bytes;
/// the retry reads T again and refuses (`operation_terminal_conflict`),
/// and the slot stays held.
#[test]
fn dd009_a_transferred_release_reads_t_again_on_every_attempt() {
    let (lab, id, _) = sealed_with_the_slot_held();
    let (control, record) = (lab.control.clone(), phase_two_of(&lab, &id));
    lab.control.hook(Op::Put, CONTROL, move || {
        reformat(&control, &record);
        let state = control.raw(CONTROL).unwrap();
        control.set_raw(CONTROL, &state);
    });
    let deployments = lab.deployments();
    let error = deployments
        .ops
        .release(&deployments.objects, &lab.intent(&id), NOW)
        .unwrap_err();
    assert_eq!(error.code, "operation_terminal_conflict");
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Reserved { operation_id, .. }) if operation_id == id
    ));
}

/// DD-009 decision 28: only a settled, landed, headless T of an unrouted
/// tenant seals `Transferred` (a T with a head, or of a routed tenant, is
/// pinned by the transfer-verbs and routed-tenant tests). Before T
/// (reserved, never worked) and while T is dispatched but unsettled, the
/// seal refuses (`operation_not_terminal`) with nothing written. A T step
/// the operation journal holds unsettled (its settle refused after T
/// landed) holds the seal (`cleanup_pending`): T stays landed and the slot
/// held, and nothing is sealed.
#[test]
fn dd009_only_a_settled_landed_headless_t_seals_transferred() {
    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let deployments = lab.deployments();
    let release = || {
        deployments
            .ops
            .release(&deployments.objects, &lab.intent(&id), NOW)
            .unwrap_err()
            .code
    };
    let before = lab.objects();
    assert_eq!(release(), "operation_not_terminal", "before T");
    assert_eq!(lab.objects(), before);
    let target = lab.target.clone();
    before_dispatch(&lab.control, move || {
        target.fault(Op::Get, guard::OBJECT, Fault::Refuse, 0, 1);
    });
    lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
    let before = lab.objects();
    assert_eq!(release(), "operation_not_terminal", "dispatched");
    assert_eq!(lab.objects(), before);

    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let (control, journal) = (lab.control.clone(), journal_object(&id));
    on_guard_write(&lab.target, "held", move || {
        control.fault(Op::Put, &journal, Fault::Refuse, 1, 1)
    });
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert!(
        error.message.contains("is not recorded"),
        "{}",
        error.message
    );
    let steps = lab.deployments().ops.journal(&id).unwrap().steps;
    assert!(
        matches!(steps.as_slice(), [step] if step.outcome == StepOutcome::Uncertain {}),
        "{steps:?}"
    );
    let before = lab.objects();
    let deployments = lab.deployments();
    let error = deployments
        .ops
        .release(&deployments.objects, &lab.intent(&id), NOW)
        .unwrap_err();
    assert_eq!(error.code, "cleanup_pending");
    assert_eq!(lab.objects(), before, "nothing is sealed");
    assert_eq!(lab.record().epoch, 2);
    assert!(matches!(lab.slot(SEEDED), Some(Slot::Reserved { .. })));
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
        run_to(
            &f.deployments(),
            &tenants::Store::for_test(Vec::new()),
            None,
            command,
            NOW,
            &mut std::io::sink(),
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
        request: RequestSource::File(
            request("transfer-1", ROUTED, &report)
                .to_string()
                .into_bytes(),
        ),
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
        preflight: None,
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
        work: TransferWorkSource::Operation {
            operation: readers,
            suffix: None,
        },
        attempt: "worker-1".into(),
        authority: authority(&target, AUTHORITY),
    })
    .unwrap_err();
    assert_eq!(error.code, "operation_request_invalid");
}

/// Review ac151bd1 test 2: the HTTPS cancel of a transfer changes nothing
/// at any stage of its phase two: before T is dispatched (its
/// acknowledgement refused), dispatched and unsettled (`Reconciling`), and
/// landed (`TransferPrepared`, its slot held for the suffix). Each answers
/// `transfer_cli_only` (409) with nothing written. Once T was dispatched,
/// the command-line cancel answers `transfer_dispatched` with the slot, the
/// guard and the authority unchanged.
#[tokio::test]
async fn dd009_an_https_cancel_of_a_transfer_changes_nothing_at_any_stage() {
    for stage in ["not_dispatched", "dispatched", "landed"] {
        let f = fixture();
        let target = Arc::new(Memory::default());
        let writer = served(&target, AUTHORITY, Some(WriterProfile::DisposableV1));
        let report = run_on(
            &f.memory,
            None,
            Command::TransferReport {
                tenant: ROUTED.into(),
                authority: authority(&target, AUTHORITY),
            },
        )
        .unwrap();
        let submitted = run_on(
            &f.memory,
            None,
            Command::Transfer {
                tenant: ROUTED.into(),
                request: RequestSource::File(
                    request("transfer-1", ROUTED, &report)
                        .to_string()
                        .into_bytes(),
                ),
                authority: authority(&target, AUTHORITY),
            },
        )
        .unwrap();
        let id = submitted["operation"]["operation_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let work = || work_on(&f.memory, &target, None, &id, "worker-1");
        match stage {
            "not_dispatched" => {
                let store = AuthorityStore::new(target.clone(), AUTHORITY.into());
                store
                    .advance_head(&writer, &store.read().unwrap(), head(11))
                    .unwrap();
                assert_eq!(
                    work().unwrap_err().code,
                    "transfer_acknowledgement_mismatch"
                );
            }
            "dispatched" => {
                let store = target.clone();
                before_dispatch(&f.memory, move || {
                    store.fault(Op::Get, guard::OBJECT, Fault::Refuse, 0, 1);
                });
                assert_eq!(work().unwrap_err().code, "lifecycle_guard_unavailable");
            }
            _ => {
                assert_eq!(work().unwrap_err().code, "qualification_missing");
            }
        }
        let status = run_on(
            &f.memory,
            None,
            Command::Status {
                operation: id.clone(),
            },
        )
        .unwrap();
        assert_eq!(status["transfer"]["stage"], stage);
        let before = (dump(&f.memory), dump(&target));
        let (code, body) = f
            .action(&status["operation"], "cancel", "rest-cancel", json!({}))
            .await;
        assert_eq!(
            (code, body["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("transfer_cli_only")),
            "{stage}: {body}"
        );
        assert_eq!((dump(&f.memory), dump(&target)), before, "{stage}");
        if stage != "not_dispatched" {
            let error = cancel_on(&f.memory, &target, &id, "cli-cancel").unwrap_err();
            assert_eq!(error.code, "transfer_dispatched", "{stage}");
            assert_eq!(
                (dump(&f.memory), dump(&target)),
                before,
                "{stage}: slot, guard and authority unchanged"
            );
        }
    }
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
        let error = command_line(&args(refused)).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments") && error.contains(detail),
            "{refused:?}: {error}"
        );
    }
    let error = command_line(&args(&[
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

/// DD-009 E7 item 0 amendment 3 P3: `work` takes a staged suffix run's
/// flags all together, and only for the work of one transfer, with the
/// stage's attempt and fence in `transfer-stage`'s grammar. Anything else
/// is refused before the admin directory or any store is touched.
#[test]
fn cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer() {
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
    let operation = "2".repeat(32);
    let operation = operation.as_str();
    let one = [
        "work",
        "--operation",
        operation,
        "--authority-target-file",
        "missing-authority.json",
    ];
    let suffix = [
        ["--suffix-attempt", "stage-1"],
        ["--suffix-fence", "7"],
        ["--campaign-binding-file", "binding.json"],
        ["--evidence-target-file", "evidence.json"],
        ["--c4-foundation-file", "foundation.json"],
        ["--c4-live-file", "live.json"],
        ["--successor-route-file", "route.json"],
    ];
    fn with<'a>(base: &[&'a str], flags: &[[&'a str; 2]]) -> Vec<&'a str> {
        base.iter()
            .copied()
            .chain(flags.iter().flatten().copied())
            .collect()
    }
    let refused = |values: &[&str], detail: &str| {
        let error = command_line(&args(values)).unwrap_err();
        assert!(
            error.starts_with("invalid_arguments") && error.contains(detail),
            "{values:?}: {error}"
        );
    };
    for missing in 0..suffix.len() {
        let mut flags = suffix.to_vec();
        let [name, _] = flags.remove(missing);
        refused(
            &with(&one, &flags),
            &format!("{name} is required with the suffix flags"),
        );
    }
    refused(
        &with(&one, &[["--evidence-shared-key-file", "key"]]),
        "--suffix-attempt is required with the suffix flags",
    );
    let bases: [&[&str]; 2] = [&["work", "--operation", operation], &["work"]];
    for base in bases {
        refused(
            &with(base, &suffix),
            "the suffix flags apply only to the work of one transfer (--operation and --authority-target-file)",
        );
    }
    let others: [&[&str]; 2] = [
        &[
            "transfer-stage",
            "--operation",
            operation,
            "--authority-target-file",
            "t.json",
        ],
        &["status", "--operation", operation],
    ];
    for base in others {
        refused(&with(base, &suffix), "is not an option of this command");
    }
    let long = "a".repeat(129);
    let attempt = "--suffix-attempt must be 1 to 128 characters";
    let fence = "--suffix-fence must be a positive safe integer";
    for (index, value, detail) in [
        (0, "", attempt),
        (0, "stage/1", attempt),
        (0, "stage 1", attempt),
        (0, long.as_str(), attempt),
        (1, "0", fence),
        (1, "-7", fence),
        (1, "+7", fence),
        (1, "07", fence),
        (1, "7.0", fence),
        (1, "9007199254740992", fence),
    ] {
        let mut flags = suffix;
        flags[index][1] = value;
        refused(&with(&one, &flags), detail);
    }
    let keyed = [&suffix[..], &[["--evidence-shared-key-file", "key"]]].concat();
    for flags in [&suffix[..], &keyed[..]] {
        let error = command_line(&args(&with(&one, flags))).unwrap_err();
        assert!(
            error.starts_with("invalid_target: the authority target file"),
            "accepted, so the authority target file is read: {error}"
        );
    }
    assert!(USAGE.contains(
        "; the work of a transfer also takes the flags of a staged suffix run, all together: --suffix-attempt <id> --suffix-fence <n> --campaign-binding-file <file> --evidence-target-file <file> [--evidence-shared-key-file <file>] --c4-foundation-file <file> --c4-live-file <file> --successor-route-file <file>;"
    ));
}

/// A route that decodes strictly (CR-I8-2's `--successor-route-file`). The
/// runs below refuse before any check compares it with a transfer.
fn successor_route() -> crate::server::control_state::Route {
    let mut route = crate::server::control_state::Route::dedicated_for_test(SEEDED, 2);
    route.reader = None;
    route
}

/// DD-009 E7 item 0 amendment 3 P3 (ruling 5(c)): a staged suffix run's
/// runner is decided before `work` does anything else, from the files its
/// flags name. Its invocation is read and checked first, so a binding file
/// that is not a binding refuses (`invocation_file_invalid`) where the same
/// work without the suffix flags goes on to the operation
/// (`operation_not_found`), and a missing file refuses naming the flag's
/// own file. Nothing contacts a store: every target is a loopback emulator
/// on a closed port.
///
/// CR-I8-2 (addition 1): the successor route file is read first, once,
/// bounded at 16 KiB, and decoded strictly as a route. A file that cannot be
/// read, is larger than the bound, or is not exactly a route refuses 400
/// `invocation_file_invalid`, naming the flag and never its contents, before
/// any other file is read.
#[test]
fn cli_a_staged_work_decides_its_runner_first_from_its_own_files() {
    let directory = tempfile::tempdir().unwrap();
    let (_, value) = super::runtime_files(directory.path());
    let admin = directory.path().join("admin");
    std::fs::create_dir(&admin).unwrap();
    let write = |name: &str, contents: &str| {
        let path = directory.path().join(name);
        std::fs::write(&path, contents).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let authority = write(
        "authority.json",
        r#"{"account":"devstoreaccount1","container":"data","coordination_container":"authority","prefix":"authority/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#,
    );
    let evidence = write(
        "evidence.json",
        r#"{"account":"devstoreaccount1","container":"evidence","prefix":"c4/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}"#,
    );
    let binding = write("binding.json", "{}");
    let reference = write("reference.json", "{}");
    let route = serde_json::to_string(&successor_route()).unwrap();
    let route_file = write("route.json", &route);
    let key = value["shared_key_file"].as_str().unwrap();
    let admin = admin.to_str().unwrap();
    let mut work = vec![
        "work",
        "--operation",
        "0",
        "--authority-target-file",
        authority.as_str(),
        "--authority-shared-key-file",
        key,
        "--target-file",
        value["target_file"].as_str().unwrap(),
        "--object",
        "control/state.json",
        "--admin-dir",
        admin,
        "--shared-key-file",
        key,
    ];
    let run = |values: &[&str]| {
        command_line(&values.iter().map(OsString::from).collect::<Vec<_>>()).unwrap_err()
    };
    let error = run(&work);
    assert!(error.starts_with("operation_not_found"), "{error}");
    work.extend([
        "--suffix-attempt",
        "stage-1",
        "--suffix-fence",
        "1",
        "--campaign-binding-file",
        binding.as_str(),
        "--evidence-target-file",
        evidence.as_str(),
        "--evidence-shared-key-file",
        key,
        "--c4-foundation-file",
        reference.as_str(),
        "--c4-live-file",
        reference.as_str(),
        "--successor-route-file",
        route_file.as_str(),
    ]);
    let error = run(&work);
    assert!(
        error.starts_with("invocation_file_invalid: the campaign binding file is not"),
        "{error}"
    );
    let missing = directory.path().join("missing.json");
    let missing = missing.to_str().unwrap();
    for (flag, refusal) in [
        (
            "--campaign-binding-file",
            "invocation_file_invalid: the campaign binding file could not be read",
        ),
        (
            "--evidence-target-file",
            "invalid_target: the evidence target file could not be read",
        ),
        (
            "--c4-foundation-file",
            "invocation_file_invalid: the C4 foundation reference file could not be read",
        ),
        (
            "--c4-live-file",
            "invocation_file_invalid: the C4 live reference file could not be read",
        ),
        (
            "--successor-route-file",
            "invocation_file_invalid: --successor-route-file: the file could not be read",
        ),
        ("--evidence-shared-key-file", "invalid_shared_key: "),
    ] {
        let mut changed = work.clone();
        let at = changed.iter().position(|value| *value == flag).unwrap();
        changed[at + 1] = missing;
        let error = run(&changed);
        assert!(error.starts_with(refusal), "{flag}: {error}");
    }
    // The route is read before any other file, so its refusal wins over a
    // missing evidence target file, and it never echoes the file.
    let secret = "SECRET-ROUTE-VALUE";
    let at_bound = format!("{route}{}", " ".repeat(16 * 1024 - route.len()));
    let over = format!("{at_bound} ");
    let mut extra: serde_json::Value = serde_json::from_str(&route).unwrap();
    extra["extra"] = secret.into();
    for (name, contents, refusal) in [
        (
            "over.json",
            over,
            "invocation_file_invalid: --successor-route-file: route exceeds the 16 KiB bound",
        ),
        (
            "secret.json",
            format!(r#"{{"tenant":"{secret}"}}"#),
            "invocation_file_invalid: --successor-route-file: invalid route JSON",
        ),
        (
            "extra.json",
            extra.to_string(),
            "invocation_file_invalid: --successor-route-file: invalid route JSON",
        ),
        (
            "duplicate.json",
            route.replacen('{', &format!(r#"{{"audience":"{secret}","#), 1),
            "invocation_file_invalid: --successor-route-file: invalid route JSON",
        ),
    ] {
        let file = write(name, &contents);
        let mut changed = work.clone();
        let at = changed
            .iter()
            .position(|value| *value == "--successor-route-file")
            .unwrap();
        changed[at + 1] = file.as_str();
        let at = changed
            .iter()
            .position(|value| *value == "--evidence-target-file")
            .unwrap();
        changed[at + 1] = missing;
        let error = run(&changed);
        assert!(
            error.starts_with(refusal) && !error.contains(secret),
            "{name}: {error}"
        );
    }
    let file = write("at-bound.json", &at_bound);
    let mut changed = work.clone();
    let at = changed
        .iter()
        .position(|value| *value == "--successor-route-file")
        .unwrap();
    changed[at + 1] = file.as_str();
    let error = run(&changed);
    assert!(
        error.starts_with("invocation_file_invalid: the campaign binding file is not"),
        "a route at the bound is read: {error}"
    );
}

/// Review ac151bd1 test 6, end to end with the seed-publish facade
/// (decision 23(c)): seed-publish creates the managed authority from the
/// seed's lineage and publishes the seed as its E=1 head; the transfer verbs
/// then move it to E=2 with the seed set as the base. The transfer keeps its
/// slot (T moved a head, so the steps after T remain) and enables writes for
/// the successor. The seed publisher is fenced, and a rerun of seed-publish
/// refuses (`seed_publish_base_present`) with nothing written.
#[test]
fn dd009_a_published_seed_is_the_base_of_its_first_transfer() {
    let seed = Seed::new();
    let mut published = None;
    let lab = Lab::build_over(false, None, |target| {
        published = Some(seed.publish(target).unwrap());
        claimant(target)
    });
    let receipt = published.unwrap();
    let seeded = lab.record();
    assert_eq!(
        (seeded.epoch, seeded.base.as_ref(), seeded.head.as_ref()),
        (1, None, Some(&receipt.head))
    );
    assert_eq!(seeded.writer_id.as_ref(), Some(&receipt.writer_id));
    assert_eq!(seeded.writer_profile, Some(WriterProfile::DisposableV1));
    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["target"]["lineage"], seeded.lineage.as_str());
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    unqualified(&lab, &id, "worker-1");
    assert_eq!(lab.status(&id)["transfer"]["epoch"], 2);
    let landed = lab.record();
    assert_eq!(landed.epoch, 2);
    assert_eq!(
        landed.base.as_ref(),
        Some(&receipt.head),
        "the seed is the base"
    );
    assert!(landed.head.is_none() && landed.writer_id.is_none());
    assert_eq!(
        (&landed.lineage, landed.writer_profile),
        (&seeded.lineage, Some(WriterProfile::DisposableV1))
    );
    assert!(
        matches!(lab.slot(SEEDED), Some(Slot::Reserved { operation_id, .. }) if operation_id == id),
        "{:?}",
        lab.slot(SEEDED)
    );
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    assert!(matches!(
        store.verify_writer(&lab.writer),
        Err(AuthorityError::Fenced { .. })
    ));
    let objects = lab.objects();
    let refused = seed.publish(&lab.target).unwrap_err();
    assert_eq!(refused.code, "seed_publish_base_present");
    assert_eq!(lab.objects(), objects, "nothing written");
}

/// Review ac151bd1 test 6, the headless path: a seed-publish that stopped
/// after its claim (its first archive upload refused) leaves a claimed
/// authority with neither head nor base, and a rerun refuses
/// (`seed_publish_claimed`). The managed transfer clears the claim: it is
/// headless, so it ends at T (E=2, decision 28) and frees the tenant and the
/// guard. Seed-publish then publishes at E=2, with the writer ID its claim
/// generated (ruling R1). A second transfer moves the authority to E=3 with
/// the seed as the base, and keeps its slot.
#[test]
fn dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again() {
    let seed = Seed::new();
    let lab = Lab::build_over(false, None, |target| {
        seed.data.fault(Op::Put, "", Fault::Refuse, 0, 1);
        seed.publish(target).unwrap_err();
        claimant(target)
    });
    let claimed = lab.record();
    assert_eq!(claimed.epoch, 1);
    assert!(
        claimed.writer_id.is_some() && claimed.head.is_none() && claimed.base.is_none(),
        "{claimed:?}"
    );
    let objects = lab.objects();
    let refused = seed.publish(&lab.target).unwrap_err();
    assert_eq!(refused.code, "seed_publish_claimed");
    assert_eq!(lab.objects(), objects, "nothing written");

    let report = lab.report(SEEDED).unwrap();
    let first = lab.reserved(&request("transfer-1", SEEDED, &report));
    let worked = lab.work(&first, "worker-1").unwrap();
    assert_eq!(worked["transfer"]["epoch"], 2, "{worked}");
    assert_eq!(worked["transfer"]["ended"], true);
    assert!(matches!(
        lab.terminal(&first),
        Some(TerminalOutcome::Transferred { .. })
    ));
    assert_eq!(lab.guard(), Some((State::Released, first.clone())));
    assert!(matches!(
        AuthorityStore::new(lab.target.clone(), AUTHORITY.into()).verify_writer(&lab.writer),
        Err(AuthorityError::Fenced { .. })
    ));

    let receipt = seed.publish(&lab.target).unwrap();
    assert_eq!((receipt.epoch, receipt.head.epoch), (2, 2));
    let seeded = lab.record();
    assert_eq!(
        (seeded.epoch, seeded.base.as_ref(), seeded.head.as_ref()),
        (2, None, Some(&receipt.head))
    );
    assert_eq!(seeded.writer_id.as_ref(), Some(&receipt.writer_id));
    assert_ne!(seeded.writer_id, claimed.writer_id, "a fresh claim");
    assert_eq!(
        lab.guard(),
        Some((State::Released, first.clone())),
        "seed-publish never writes the guard"
    );

    let report = lab.report(SEEDED).unwrap();
    assert_eq!(report["target"]["lifecycle_generation"], "2");
    let second = lab.reserved(&request("transfer-2", SEEDED, &report));
    unqualified(&lab, &second, "worker-2");
    assert_eq!(lab.status(&second)["transfer"]["epoch"], 3);
    let landed = lab.record();
    assert_eq!(landed.epoch, 3);
    assert_eq!(
        landed.base.as_ref(),
        Some(&receipt.head),
        "the seed is the base"
    );
    assert!(landed.head.is_none() && landed.writer_id.is_none());
    assert!(
        matches!(lab.slot(SEEDED), Some(Slot::Reserved { operation_id, .. }) if operation_id == second),
        "{:?}",
        lab.slot(SEEDED)
    );
    assert_eq!(lab.guard(), Some((State::WriteEnabled, second)));
}

/// A managed transfer of the seeded tenant whose T landed (E=2) while the
/// write sealing it was refused: the work of `worker-1` fails, its phase
/// two stays `Reconciling` (stage `dispatched`), the guard stays `Held`
/// (no handoff) and the slot stays held. Returns the lab, the operation ID
/// and its phase-two operation ID.
fn landed_unsealed() -> (Lab, String, String) {
    landed_unsealed_in(Lab::managed())
}

/// [`landed_unsealed`] in `lab`.
fn landed_unsealed_in(lab: Lab) -> (Lab, String, String) {
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let control = lab.control.clone();
    on_phase_two_write(&lab.control, "reconciling", move |_| {
        control.fault(Op::Put, "failover-operations/", Fault::Refuse, 0, 1)
    });
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "transfer_indeterminate", "{}", error.message);
    assert_eq!(lab.record().epoch, 2, "T landed");
    let status = lab.status(&id);
    assert_eq!(status["transfer"]["stage"], "dispatched", "{status}");
    assert_eq!(lab.guard(), Some((State::Held, id.clone())));
    let phase_two = status["transfer"]["phase_two_operation_id"]
        .as_str()
        .unwrap()
        .to_owned();
    (lab, id, phase_two)
}

/// A managed transfer of the seeded tenant whose T was dispatched but did
/// not land: its compare-and-swap's outcome was unknown and it was not
/// applied, so the work fails with the phase two `Reconciling` and the
/// authority unchanged at E=1. Returns the lab and the operation ID.
fn dispatched_unlanded() -> (Lab, String) {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let target = lab.target.clone();
    before_dispatch(&lab.control, move || {
        target.fault(Op::Put, "authority.json", Fault::Before, 0, 1)
    });
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "transfer_indeterminate", "{}", error.message);
    assert_eq!(lab.record().epoch, 1, "T did not land");
    assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched");
    (lab, id)
}

/// `settle_landed` of transfer `id` over the target's authority.
fn settle_landed(lab: &Lab, id: &str) -> Result<Option<TransferLanded>, ApiError> {
    settle_over(lab, id, AUTHORITY)
}

/// `settle_landed` of transfer `id` over the authority under `prefix`.
fn settle_over(lab: &Lab, id: &str, prefix: &str) -> Result<Option<TransferLanded>, ApiError> {
    let deployments = lab.deployments();
    transfer::settle_landed(
        &deployments.ops,
        &deployments.objects,
        &authority(&lab.target, prefix),
        &lab.intent(id),
    )
}

/// The authority record and its version.
fn observed(lab: &Lab) -> crate::server::authority::Observed {
    AuthorityStore::new(lab.target.clone(), AUTHORITY.into())
        .read()
        .unwrap()
}

/// DD-009 decision 23(e), slice E (E2): T landed but the attempt that sent
/// it ended before sealing it. A later settlement (`settle_landed`, as a
/// resumer runs it) seals the phase two `TransferPrepared` on G4's exact
/// `Landed`, reads it back and mints the `TransferLanded`: the operation,
/// its lifecycle generation and phase-two operation, the epoch T moved to,
/// the SHA-256 of the sealed bytes, not headless, and T's candidate record
/// (E=2, the old head frozen as the base, no writer). It claims nothing (the
/// operation's journal and fence are unchanged), writes no authority (the
/// same record and version), keeps the guard `Held` and the slot held, and
/// grants nothing: a fresh attempt's work is still refused, with nothing
/// written. A second settlement writes nothing. The attempt that sent T
/// then finishes its work (the handoff and T's journal step) with the same
/// receipt, up to the suffix, which production does not run (ruling D9:
/// `qualification_missing`). The sealed record outlives the authority: once the successor
/// has claimed E=2 and published a head, a settlement still mints the same
/// `TransferLanded`, writing nothing.
#[test]
fn dd009_e2_a_resumer_settles_a_landed_t_and_mints_it_from_the_sealed_bytes() {
    let (lab, id, phase_two) = landed_unsealed();
    let before = observed(&lab);
    let fence = format!("{PREFIX}/operations/{id}/fence.json");
    let kept = (
        lab.control.raw(&journal_object(&id)),
        lab.control.raw(&fence),
        lab.target.raw(&guard_object()),
        lab.slot(SEEDED),
    );
    let minted = settle_landed(&lab, &id).unwrap().expect("T landed");
    let sealed = lab.control.raw(&phase_two_object(&phase_two)).unwrap();
    assert_eq!(minted.operation_id(), id);
    assert_eq!(
        minted.lifecycle_generation(),
        failover::api::DecimalU64::from(1)
    );
    assert_eq!(minted.phase_two_id(), phase_two);
    assert_eq!(minted.epoch(), 2);
    assert_eq!(minted.receipt(), sha256_hex(&sealed));
    assert!(!minted.headless());
    assert_eq!(minted.record(), &before.record);
    assert_eq!(
        before.record.base,
        Some(head(10)),
        "the old head is the base"
    );
    assert!(before.record.head.is_none() && before.record.writer_id.is_none());
    let record: Value = serde_json::from_slice(&sealed).unwrap();
    assert_eq!(record["status"]["phase"], "transfer_prepared");
    assert_eq!(lab.status(&id)["transfer"]["stage"], "landed");
    assert_eq!(observed(&lab), before, "the settlement wrote the authority");
    assert_eq!(
        (
            lab.control.raw(&journal_object(&id)),
            lab.control.raw(&fence),
            lab.target.raw(&guard_object()),
            lab.slot(SEEDED),
        ),
        kept,
        "the settlement claimed, handed over or released"
    );
    let objects = lab.objects();
    let again = settle_landed(&lab, &id).unwrap().unwrap();
    assert_eq!(again.receipt(), minted.receipt());
    assert_eq!(lab.objects(), objects, "a second settlement wrote");
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven");
    assert_eq!(lab.objects(), objects, "a fresh attempt wrote");

    let worked = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(worked.code, "qualification_missing", "{}", worked.message);
    let journal = lab.deployments().ops.journal(&id).unwrap();
    assert!(
        transfer::journaled(&lab.intent(&id), &journal, minted.receipt()).unwrap(),
        "T is recorded with the minted receipt"
    );
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.clone())));
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    let (successor, claimed) = store.claim(&store.read().unwrap(), 43).unwrap();
    let mut next = head(20);
    next.epoch = 2;
    store.advance_head(&successor, &claimed, next).unwrap();
    assert!(lab.record().head.is_some(), "the successor serves");
    let objects = lab.objects();
    let after = settle_landed(&lab, &id).unwrap().unwrap();
    assert_eq!(after.receipt(), minted.receipt());
    assert_eq!(
        after.record(),
        minted.record(),
        "T's record, not the live one"
    );
    assert_eq!(
        lab.objects(),
        objects,
        "a settlement after the successor wrote"
    );
}

/// DD-009 decision 23(e), slice E (E2): only an exact `Landed` T settles.
/// Before any phase two exists, and while T was never dispatched (the work
/// refused the acknowledgement of a report the authority outran), there is
/// nothing to settle (`None`). A dispatched T whose compare-and-swap did
/// not land and whose version is not retired may still land:
/// `transfer_indeterminate`. Once the old writer advanced its head under a
/// new version at E, T can never land (`Lost`); once another claim moved
/// the authority to E+1 without T's record, whether T landed cannot be read
/// from it (`Overtaken`); both refuse `transfer_refused`. None of these
/// writes anything, and the phase two stays where it was.
#[test]
fn dd009_e2_only_an_exact_landed_t_settles() {
    let unchanged = |lab: &Lab, id: &str, expected: Result<(), &str>, contains: &str| {
        let objects = lab.objects();
        let authority = observed(lab);
        let stage = lab.status(id)["transfer"]["stage"].clone();
        match (settle_landed(lab, id), expected) {
            (Ok(None), Ok(())) => {}
            (Err(error), Err(code)) => {
                assert_eq!(error.code, code, "{}", error.message);
                assert!(error.message.contains(contains), "{}", error.message);
            }
            (other, _) => panic!("{contains}: {other:?}"),
        }
        assert_eq!(lab.objects(), objects, "{contains}: wrote");
        assert_eq!(observed(lab), authority, "{contains}: wrote the authority");
        assert_eq!(lab.status(id)["transfer"]["stage"], stage, "{contains}");
    };

    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    assert_eq!(lab.status(&id)["transfer"]["stage"], "absent");
    unchanged(&lab, &id, Ok(()), "absent");

    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    store
        .advance_head(&lab.writer, &store.read().unwrap(), head(11))
        .unwrap();
    let error = lab.work(&id, "worker-1").unwrap_err();
    assert_eq!(error.code, "transfer_acknowledgement_mismatch");
    assert_eq!(lab.status(&id)["transfer"]["stage"], "not_dispatched");
    unchanged(&lab, &id, Ok(()), "not dispatched");

    let (lab, id) = dispatched_unlanded();
    unchanged(
        &lab,
        &id,
        Err("transfer_indeterminate"),
        "outcome is unknown",
    );

    let (lab, id) = dispatched_unlanded();
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    store
        .advance_head(&lab.writer, &store.read().unwrap(), head(11))
        .unwrap();
    unchanged(
        &lab,
        &id,
        Err("transfer_refused"),
        "T did not land and never can",
    );

    let (lab, id) = dispatched_unlanded();
    let store = AuthorityStore::new(lab.target.clone(), AUTHORITY.into());
    let current = store.read().unwrap();
    let mut foreign = current.record.clone();
    foreign.epoch += 1;
    foreign.base = foreign.head.take().or(foreign.base);
    foreign.writer_id = None;
    foreign.claimed_unix_ms = None;
    foreign.phase = Phase::Recovering;
    foreign.revision = "d".repeat(32);
    store.transfer_exact(&current, &foreign).unwrap();
    assert_eq!(lab.record(), foreign, "another operation's T");
    unchanged(
        &lab,
        &id,
        Err("transfer_refused"),
        "moved past the transfer's epoch",
    );
}

/// DD-009 decision 23(e), slice E (E2): a settlement proves what it seals.
/// Each row starts from a T that landed unsealed, changes one thing, and the
/// settlement refuses with nothing written (the phase two stays
/// `Reconciling`): the guard released, or held by another operation; the
/// tenant's slot held by another operation; the reservation claim removed,
/// or superseded by a newer claim of the target; the authority of another
/// prefix (refused before anything is read). A requested cancellation does
/// not stop a settlement (FR-006). A sealed record changed after the seal
/// no longer reads back, so nothing is minted from it.
#[test]
fn dd009_e2_a_settlement_refuses_what_it_cannot_prove() {
    fn claim(lab: &Lab) -> String {
        lab.control
            .names()
            .into_iter()
            .find(|name| name.contains("failover-reservations/"))
            .unwrap()
    }
    type Edit = fn(&Lab, &str) -> &'static str;
    let rows: [(&str, Edit, &str); 6] = [
        (
            "guard released",
            |lab, _| {
                edit_json(&lab.target, &guard_object(), |guard| {
                    guard["state"] = json!("released")
                });
                AUTHORITY
            },
            "operation_terminal",
        ),
        (
            "guard held by another operation",
            |lab, _| {
                edit_json(&lab.target, &guard_object(), |guard| {
                    guard["operation_id"] = json!("f".repeat(32))
                });
                AUTHORITY
            },
            "lifecycle_guard_held",
        ),
        (
            "slot held by another operation",
            |lab, _| {
                edit_json(&lab.control, CONTROL, |state| {
                    state["lifecycle"][0]["slot"]["operation_id"] = json!("f".repeat(32))
                });
                AUTHORITY
            },
            "lifecycle_slot_foreign",
        ),
        (
            "claim removed",
            |lab, _| {
                lab.control.remove(&claim(lab));
                AUTHORITY
            },
            "transfer_refused",
        ),
        (
            "claim superseded",
            |lab, _| {
                let name = claim(lab);
                let newer = name.replace(&format!("{:020}.json", 2), &format!("{:020}.json", 3));
                assert_ne!(newer, name);
                lab.control.set_raw(&newer, b"{}");
                AUTHORITY
            },
            "transfer_refused",
        ),
        (
            "another prefix",
            |_, _| "other/",
            "lifecycle_target_mismatch",
        ),
    ];
    for (name, edit, code) in rows {
        let (lab, id, _) = landed_unsealed();
        let prefix = edit(&lab, &id);
        let objects = lab.objects();
        let authority = observed(&lab);
        let error = settle_over(&lab, &id, prefix).unwrap_err();
        assert_eq!(error.code, code, "{name}: {}", error.message);
        assert_eq!(lab.objects(), objects, "{name}: wrote");
        assert_eq!(observed(&lab), authority, "{name}: wrote the authority");
        assert_eq!(lab.status(&id)["transfer"]["stage"], "dispatched", "{name}");
    }

    let (lab, id, phase_two) = landed_unsealed();
    edit_json(&lab.control, CONTROL, |state| {
        state["lifecycle"][0]["slot"]["cancellation_requested"] = json!(true)
    });
    let minted = settle_landed(&lab, &id).unwrap().expect("settled");
    assert_eq!(minted.epoch(), 2);
    edit_json(&lab.control, &phase_two_object(&phase_two), |record| {
        record["status"]["operation_generation"] = json!("99")
    });
    let objects = lab.objects();
    let error = settle_landed(&lab, &id).unwrap_err();
    assert_eq!(error.code, "transfer_refused", "{}", error.message);
    assert_eq!(lab.objects(), objects, "a changed seal: wrote");
}

/// DD-009 slice E6, through the command line. A transfer whose T moved a
/// head keeps its slot: `reserved` (T landed). Once its suffix publishes
/// the successor's route (E4) the status shows `activated` with the
/// transfer's own next step. Sealed with the guard's release failing, it
/// shows `succeeded` with the release still to run. `work` by another
/// attempt then finishes it with no claim and no T: the authority record
/// and the operation journal are unchanged, the guard and then the slot
/// are released, and the status shows the transfer ended.
#[test]
fn dd009_e6_work_finishes_a_sealed_suffix_with_no_claim_and_no_t() {
    let lab = Lab::build(Some(WriterProfile::DisposableV1), true, None, false);
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("e6", SEEDED, &report));
    unqualified(&lab, &id, "worker-1");
    assert_eq!(lab.status(&id)["operation"]["phase"], "reserved");
    let deployments = lab.deployments();
    let (ops, objects) = (&deployments.ops, &deployments.objects);
    let intent = lab.intent(&id);
    let landed = transfer::landed(ops, &intent).unwrap().unwrap();
    let predecessor = ops.suffix_predecessor(&id).unwrap();
    let owned = ops
        .claim_suffix(objects, &intent, "suffix-a", &landed, &predecessor)
        .unwrap();
    let mut route = Route::dedicated_for_test(SEEDED, landed.epoch());
    route.reader = None;
    let published = objects
        .update(NOW, |s| {
            s.transfer_route(
                SEEDED,
                &id,
                owned.lifecycle_generation(),
                None,
                &route,
                s.generation() + 1,
                &"7".repeat(64),
            )
        })
        .unwrap();
    let Some(Slot::Reserved {
        receipt: Some(receipt),
        ..
    }) = published.lifecycle(SEEDED).map(|entry| &entry.slot)
    else {
        panic!("the route's receipt")
    };
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "activated", "{status}");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("the successor writer's route is published"),
        "{status}"
    );
    let completion = suffix_seal_tests::commit_completion(
        ops,
        &owned,
        &suffix_seal_tests::completion(&intent, &owned, &landed, receipt),
    );
    lab.target
        .fault(Op::Put, guard::OBJECT, Fault::Refuse, 0, 1);
    let error = transfer::end_suffix(
        ops,
        objects,
        &authority(&lab.target, AUTHORITY),
        &intent,
        &owned,
        &completion,
        NOW,
    )
    .unwrap_err();
    assert_eq!(
        lab.guard(),
        Some((State::WriteEnabled, id.clone())),
        "{error:?}"
    );
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "succeeded", "{status}");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .contains("not released yet"),
        "{status}"
    );
    let record = lab.record();
    let journal = lab.control.raw(&journal_object(&id)).unwrap();
    let finished = lab.work(&id, "worker-2").unwrap();
    assert_eq!(finished["outcome"], "transferred", "{finished}");
    assert_eq!(finished["transfer"]["ended"], true, "{finished}");
    assert_eq!(finished["transfer"]["epoch"], landed.epoch(), "{finished}");
    assert_eq!(lab.record(), record, "no T");
    assert_eq!(
        lab.control.raw(&journal_object(&id)).unwrap(),
        journal,
        "no claim"
    );
    assert_eq!(lab.guard(), Some((State::Released, id.clone())));
    assert!(matches!(
        lab.slot(SEEDED),
        Some(Slot::Released { operation_id, .. }) if operation_id == id
    ));
    let status = lab.status(&id);
    assert_eq!(status["operation"]["phase"], "succeeded", "{status}");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("none: the transfer ended"),
        "{status}"
    );
}

/// `work` of the transfer `id` by `attempt` from the command line once T
/// landed in a transfer with steps after T (it moved a head, or its tenant
/// is routed): production runs no suffix (ruling D9), so the work refuses
/// (`qualification_missing`, exit 1) after T, saying T landed and is
/// recorded, with the outcome `transferred`.
fn unqualified(lab: &Lab, id: &str, attempt: &str) {
    let error = lab.work(id, attempt).unwrap_err();
    assert_eq!(error.code, "qualification_missing", "{}", error.message);
    assert!(
        error.message.ends_with(&format!(
            "; T landed and is recorded, but the transfer did not end; operation {id}, attempt {attempt}, outcome transferred"
        )),
        "{}",
        error.message
    );
}

/// The transfer `id` keeps custody after T: the guard write-enabled by it
/// (the successor may claim), its slot held with no route receipt, and
/// nothing sealed.
fn custody(lab: &Lab, id: &str) {
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.to_owned())));
    assert!(
        matches!(
            lab.slot(SEEDED),
            Some(Slot::Reserved { operation_id, receipt: None, .. }) if operation_id == id
        ),
        "{:?}",
        lab.slot(SEEDED)
    );
    assert_eq!(lab.terminal(id), None);
}

/// The transfer `id` ended through its suffix (slice E6): sealed
/// `Succeeded`, then its guard released and then its slot, and the status
/// says so.
fn ended_by_suffix(lab: &Lab, id: &str) {
    assert!(
        matches!(lab.terminal(id), Some(TerminalOutcome::Succeeded { .. })),
        "{:?}",
        lab.terminal(id)
    );
    assert_eq!(lab.guard(), Some((State::Released, id.to_owned())));
    assert!(
        matches!(lab.slot(SEEDED), Some(Slot::Released { operation_id, .. }) if operation_id == id),
        "{:?}",
        lab.slot(SEEDED)
    );
    let status = lab.status(id);
    assert_eq!(status["operation"]["phase"], "succeeded", "{status}");
    assert!(
        status["operation"]["next_step"]
            .as_str()
            .unwrap()
            .starts_with("none: the transfer ended"),
        "{status}"
    );
}

/// The newest `tenant_deployment_attempt` in the audit log.
fn last_attempt(lab: &Lab) -> Value {
    lab.log()
        .tail(50)
        .unwrap()
        .into_iter()
        .rev()
        .find(|e| e["event"] == "tenant_deployment_attempt")
        .unwrap()
}

/// The transfer `id`'s operation journal.
fn journal_of(lab: &Lab, id: &str) -> Journal {
    lab.deployments().ops.journal(id).unwrap()
}

/// A suffix runner for `work` in place of E5's driver over its ports (the
/// command line's runs none, ruling D9). It counts its runs, and claims as
/// the work's attempt unless it is `staged`.
struct Runner<'a> {
    lab: &'a Lab,
    suffix: Suffix,
    runs: Cell<usize>,
    staged: Option<transfer::StagedClaim>,
}

/// What a [`Runner`]'s suffix does.
#[derive(Clone, Copy)]
enum Suffix {
    /// What E5's driver does with every port's evidence at hand: hands over
    /// the guard (idempotent), publishes the successor's route at T's epoch
    /// (E4) and resolves the completion over the route's receipt.
    Completes,
    /// Pending for this reason, having done nothing.
    Pending(&'static str),
    /// Refuses with this code, having done nothing.
    Refuses(&'static str),
}

impl<'a> Runner<'a> {
    fn new(lab: &'a Lab, suffix: Suffix) -> Self {
        Self {
            lab,
            suffix,
            runs: Cell::new(0),
            staged: None,
        }
    }

    /// A staged run's runner (DD-009 E7 item 0 amendment 3 P3): it claims
    /// exactly `attempt` at `fence`.
    fn staged(lab: &'a Lab, suffix: Suffix, attempt: &str, fence: u64) -> Self {
        Self {
            staged: Some(transfer::StagedClaim {
                attempt: attempt.into(),
                fence,
            }),
            ..Self::new(lab, suffix)
        }
    }
}

impl transfer::SuffixRunner for Runner<'_> {
    fn ready(&self) -> Result<(), ApiError> {
        Ok(())
    }

    fn staged(&self) -> Option<&transfer::StagedClaim> {
        self.staged.as_ref()
    }

    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        self.runs.set(self.runs.get() + 1);
        match self.suffix {
            Suffix::Pending(reason) => return Ok(SuffixResult::Pending(SuffixPending { reason })),
            Suffix::Refuses(code) => return Err(conflict(code, "the suffix refused")),
            Suffix::Completes => {}
        }
        let id = owned.operation_id();
        self.lab.guards().enable_writes(SEEDED, id)?;
        let mut route = Route::dedicated_for_test(SEEDED, landed.epoch());
        route.reader = None;
        let published = self.lab.deployments().objects.update(NOW, |s| {
            let expected = match s.lifecycle(SEEDED).map(|entry| &entry.slot) {
                Some(Slot::Reserved { expected_route, .. }) => expected_route.clone(),
                _ => None,
            };
            s.transfer_route(
                SEEDED,
                id,
                owned.lifecycle_generation(),
                expected.as_deref(),
                &route,
                s.generation() + 1,
                &"7".repeat(64),
            )
        })?;
        let receipt = match published.lifecycle(SEEDED).map(|entry| &entry.slot) {
            Some(Slot::Reserved {
                receipt: Some(receipt),
                ..
            }) => receipt.clone(),
            other => panic!("the route's receipt: {other:?}"),
        };
        let intent = self.lab.intent(id);
        Ok(SuffixResult::Complete(
            suffix_seal_tests::commit_completion(
                ops,
                owned,
                &suffix_seal_tests::completion(&intent, owned, landed, &receipt),
            ),
        ))
    }
}

/// E5's driver (`driver::run_suffix`) as `work`'s suffix runner, over ports
/// whose evidence is all pending.
struct Driven;

fn waiting<T>() -> Result<T, driver::PortError> {
    Err(driver::PortError::Pending(contract::PendingReason {
        category: "Missing".into(),
        subject: "evidence".into(),
    }))
}

impl driver::HandoffPort for Driven {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, driver::PortError> {
        waiting()
    }
}

impl driver::StartupPort for Driven {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, driver::PortError> {
        waiting()
    }
}

impl driver::AdmissionPort for Driven {
    fn first_head(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, driver::PortError> {
        waiting()
    }

    fn admitted(
        &self,
        _: &contract::StartupBinding,
    ) -> Result<contract::ReceiptRef, driver::PortError> {
        waiting()
    }
}

impl driver::RoutePort for Driven {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<driver::RouteTarget, driver::PortError> {
        waiting()
    }

    fn publish(&self, _: &driver::RoutePlan) -> Result<contract::RouteBinding, driver::PortError> {
        waiting()
    }

    fn read(
        &self,
        _: &driver::RoutePlan,
    ) -> Result<Option<contract::RouteBinding>, driver::PortError> {
        waiting()
    }
}

impl driver::ClosureReplayPort for Driven {
    fn binding(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::StartupBinding,
    ) -> Result<closure::Binding, driver::PortError> {
        waiting()
    }

    fn resume(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::Resumed, driver::PortError> {
        waiting()
    }

    fn begin(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::ParentHeld, driver::PortError> {
        waiting()
    }

    fn supersede(&self, _: closure::ParentHeld) -> Result<closure::ParentHeld, driver::PortError> {
        waiting()
    }

    fn finish(
        &self,
        _: closure::ParentHeld,
    ) -> Result<closure::ResolvedClosure, driver::PortError> {
        waiting()
    }

    fn reresolve(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
        _: &str,
    ) -> Result<closure::ResolvedClosure, driver::PortError> {
        waiting()
    }
}

impl driver::ClassificationPort for Driven {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, driver::PortError> {
        waiting()
    }

    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Result<driver::VolumeOutcome, driver::PortError> {
        waiting()
    }
}

impl driver::SuffixPorts for Driven {
    type Handoff = Self;
    type Startup = Self;
    type Admission = Self;
    type Route = Self;
    type Closure = Self;
    type Classification = Self;

    fn handoff(&self) -> &Self {
        self
    }

    fn startup(&self) -> &Self {
        self
    }

    fn admission(&self) -> &Self {
        self
    }

    fn route(&self) -> &Self {
        self
    }

    fn closure(&self) -> &Self {
        self
    }

    fn classification(&self) -> &Self {
        self
    }
}

impl transfer::SuffixRunner for Driven {
    fn ready(&self) -> Result<(), ApiError> {
        Ok(())
    }

    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        let context = driver::IdentityContext {
            reservation_id: landed.phase_two_id().into(),
            reservation_generation: 1,
            context_digest: "d".repeat(64),
            measurement_profile: "measurement-v1".into(),
        };
        driver::run_suffix(ops, owned, landed, &context, self)
    }
}

/// DD-009 slice E, `work` wired to the suffix (ruling D9): production runs
/// no suffix yet. The work of a transfer whose T moved a head runs to T,
/// the handoff and T's journal step as before, then refuses
/// (`qualification_missing`, exit 1) before the suffix claims anything: T
/// stays landed and recorded, the guard write-enabled for the successor,
/// the slot held and nothing sealed, and the operation journal holds no
/// suffix. The audit event records the refusal with T. A retry by the same
/// attempt refuses the same way and writes nothing. Production never
/// resumes: a fresh attempt is refused (`actuator_fence_unproven`) with
/// nothing written, and so is one over a T whose attempt never sealed it
/// (nothing is settled).
#[test]
fn dd009_e5w_production_refuses_the_suffix_after_t_and_claims_nothing() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    unqualified(&lab, &id, "worker-1");
    assert_eq!(lab.record().epoch, 2, "T landed");
    let journal = journal_of(&lab, &id);
    assert!(journal.suffix.is_none(), "the suffix claimed nothing");
    assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
    let receipt = lab.status(&id)["transfer"]["receipt_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(transfer::journaled(&lab.intent(&id), &journal, &receipt).unwrap());
    custody(&lab, &id);
    let attempt = last_attempt(&lab);
    assert_eq!(
        (
            &attempt["outcome"],
            &attempt["code"],
            &attempt["journal_recorded"],
            &attempt["ended"]
        ),
        (
            &json!("transferred"),
            &json!("qualification_missing"),
            &json!(true),
            &json!(false)
        ),
        "{attempt}"
    );
    let objects = lab.objects();
    unqualified(&lab, &id, "worker-1");
    assert_eq!(lab.objects(), objects, "a retry writes nothing");
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven", "{}", error.message);
    assert_eq!(lab.objects(), objects, "production never resumes");

    let (lab, id, _) = landed_unsealed();
    let objects = lab.objects();
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven", "{}", error.message);
    assert_eq!(lab.objects(), objects, "production settles nothing");
}

/// DD-009 slice E, `work` wired to the suffix: where a suffix may run, the
/// work of a transfer whose T moved a head runs to T, the handoff and T's
/// journal step, then claims the suffix from the fence it read
/// (`claim_suffix`), runs it and, once it completes, ends the transfer in
/// the same invocation (`end_suffix`): sealed `Succeeded` with the slot's
/// final route receipt, then the guard released and then the slot. The
/// output and the audit event say T landed, was recorded and the transfer
/// ended. Later work by any attempt, from the command line too, finds it
/// ended: it writes nothing and runs no suffix.
#[test]
fn dd009_e5w_a_completed_suffix_ends_the_transfer_in_the_same_work() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let runner = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-1", &runner).unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    let transfer = &worked["transfer"];
    assert_eq!(
        (
            &transfer["epoch"],
            &transfer["journal_recorded"],
            &transfer["ended"],
            &transfer["suffix_pending"]
        ),
        (&json!(2), &json!(true), &json!(true), &Value::Null),
        "{worked}"
    );
    assert_eq!(runner.runs.get(), 1);
    assert_eq!(lab.record().epoch, 2);
    ended_by_suffix(&lab, &id);
    let journal = journal_of(&lab, &id);
    assert_eq!(journal.attempt.as_deref(), Some("worker-1"));
    assert!(journal.suffix.is_some(), "the suffix claimed the operation");
    let attempt = last_attempt(&lab);
    assert_eq!(
        (&attempt["outcome"], &attempt["ended"], attempt.get("code")),
        (&json!("transferred"), &json!(true), None),
        "{attempt}"
    );
    let objects = lab.objects();
    let again = lab.work_by(&id, "worker-2", &runner).unwrap();
    assert_eq!(again["transfer"]["ended"], true, "{again}");
    let again = lab.work(&id, "worker-3").unwrap();
    assert_eq!(again["transfer"]["ended"], true, "{again}");
    assert_eq!(lab.objects(), objects, "an ended transfer: nothing written");
    assert_eq!(runner.runs.get(), 1, "the suffix never runs again");
}

/// DD-009 slice E, `work` wired to the suffix (ruling D1 C): a suffix that
/// stays pending keeps custody. The work exits 0 with T landed and
/// recorded and the transfer not ended, naming why the suffix is pending,
/// and audits that; the suffix holds the operation, and the guard, the slot
/// and the reservation stay held with nothing sealed. Any attempt then
/// resumes it with no proof, no step 1-6 and no T: each run claims the
/// suffix again (the operation journal moves to it) and the authority and
/// the phase two stay unchanged. Once the suffix completes, the transfer
/// ends.
#[test]
fn dd009_e5w_a_pending_suffix_keeps_custody_and_any_attempt_resumes_it() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let pending = Runner::new(&lab, Suffix::Pending("evidence-1"));
    let worked = lab.work_by(&id, "worker-1", &pending).unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    assert_eq!(
        (
            &worked["transfer"]["journal_recorded"],
            &worked["transfer"]["ended"],
            &worked["transfer"]["suffix_pending"]
        ),
        (&json!(true), &json!(false), &json!("evidence-1")),
        "{worked}"
    );
    let attempt = last_attempt(&lab);
    assert_eq!(
        (&attempt["ended"], &attempt["suffix_pending"]),
        (&json!(false), &json!("evidence-1")),
        "{attempt}"
    );
    custody(&lab, &id);
    assert!(journal_of(&lab, &id).suffix.is_some());
    let record = lab.record();
    let phase_two = phase_two_object(
        lab.status(&id)["transfer"]["phase_two_operation_id"]
            .as_str()
            .unwrap(),
    );
    let sealed = lab.control.raw(&phase_two).unwrap();
    for attempt in ["worker-2", "worker-2", "worker-3"] {
        let worked = lab.work_by(&id, attempt, &pending).unwrap();
        assert_eq!(
            (
                &worked["transfer"]["ended"],
                &worked["transfer"]["suffix_pending"]
            ),
            (&json!(false), &json!("evidence-1")),
            "{attempt}: {worked}"
        );
        assert_eq!(journal_of(&lab, &id).attempt.as_deref(), Some(attempt));
        custody(&lab, &id);
        assert_eq!(lab.record(), record, "{attempt}: no T");
        assert_eq!(
            lab.control.raw(&phase_two).unwrap(),
            sealed,
            "{attempt}: the phase two is unchanged"
        );
    }
    assert_eq!(pending.runs.get(), 4);
    let completes = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-4", &completes).unwrap();
    assert_eq!(worked["transfer"]["ended"], true, "{worked}");
    assert_eq!(lab.record(), record, "no T");
    ended_by_suffix(&lab, &id);
}

/// DD-009 slice E, ruling D1 C: once T landed, the suffix needs no proof
/// that the attempt that sent it stopped. After the command line's work
/// refused the suffix (ruling D9) and a fresh attempt was refused
/// (`actuator_fence_unproven`: steps 1-6 need that proof), a fresh attempt
/// where the suffix may run resumes it from T's sealed record alone, with
/// no step 1-6 and no T, and ends the transfer. The failover reservation's
/// claim, a record from before T, is not read: it is unreadable here. T's
/// journal step, recorded by the attempt that sent it, stays.
#[test]
fn dd009_e5w_a_fresh_attempt_resumes_a_landed_t_without_proof() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    unqualified(&lab, &id, "worker-1");
    let error = lab.work(&id, "worker-2").unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven", "{}", error.message);
    let record = lab.record();
    for op in [Op::List, Op::Get] {
        lab.control
            .fault(op, "failover-reservations/", Fault::Refuse, 0, usize::MAX);
    }
    let runner = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-2", &runner).unwrap();
    assert_eq!(
        (
            &worked["transfer"]["epoch"],
            &worked["transfer"]["journal_recorded"],
            &worked["transfer"]["ended"]
        ),
        (&json!(2), &json!(true), &json!(true)),
        "{worked}"
    );
    assert_eq!(runner.runs.get(), 1);
    assert_eq!(lab.record(), record, "no T");
    let journal = journal_of(&lab, &id);
    assert_eq!(journal.attempt.as_deref(), Some("worker-2"));
    let receipt = lab.status(&id)["transfer"]["receipt_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(transfer::journaled(&lab.intent(&id), &journal, &receipt).unwrap());
    ended_by_suffix(&lab, &id);
}

/// DD-009 slice E, ruling D1 C with E2: T landed, but the attempt that sent
/// it ended before sealing it (its phase two `Reconciling`, the guard still
/// held). A fresh attempt where the suffix may run settles it read-only to
/// G4's exact `Landed` (`settle_landed`: sealed `TransferPrepared`), claims
/// and runs the suffix, which hands over the guard, and ends the transfer
/// with no T. Only the attempt that sent T could record it in the operation
/// journal, so the output says it is not recorded. A dispatched T that did
/// not land is not settled: the work refuses (`transfer_indeterminate`,
/// outcome `unknown`) before any suffix runs, with nothing written.
#[test]
fn dd009_e5w_a_resumer_settles_a_dispatched_t_and_runs_the_suffix() {
    let (lab, id, phase_two) = landed_unsealed_in(Lab::listed());
    let record = lab.record();
    let runner = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-2", &runner).unwrap();
    assert_eq!(worked["outcome"], "transferred", "{worked}");
    assert_eq!(
        (
            &worked["transfer"]["epoch"],
            &worked["transfer"]["journal_recorded"],
            &worked["transfer"]["ended"]
        ),
        (&json!(2), &json!(false), &json!(true)),
        "{worked}"
    );
    assert_eq!(runner.runs.get(), 1);
    assert_eq!(lab.record(), record, "no T");
    let sealed: Value =
        serde_json::from_slice(&lab.control.raw(&phase_two_object(&phase_two)).unwrap()).unwrap();
    assert_eq!(sealed["status"]["phase"], "transfer_prepared");
    ended_by_suffix(&lab, &id);

    let (lab, id) = dispatched_unlanded();
    let objects = lab.objects();
    let runner = Runner::new(&lab, Suffix::Completes);
    let error = lab.work_by(&id, "worker-2", &runner).unwrap_err();
    assert_eq!(error.code, "transfer_indeterminate", "{}", error.message);
    assert!(
        error.message.ends_with(&format!(
            "; operation {id}, attempt worker-2, outcome unknown"
        )),
        "{}",
        error.message
    );
    assert_eq!(runner.runs.get(), 0);
    assert_eq!(lab.objects(), objects, "nothing written");
}

/// DD-009 slice E, `work` wired to the suffix: a suffix that refuses ends
/// the work (exit 1) with its code, saying T landed and is recorded but the
/// transfer did not end, and audits it. Custody stays: the guard, the slot
/// and the reservation, with nothing sealed. The suffix keeps the
/// operation, so a later work resumes it and can end the transfer.
#[test]
fn dd009_e5w_a_refused_suffix_keeps_custody() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let refuses = Runner::new(&lab, Suffix::Refuses("suffix_refused_for_test"));
    let error = lab.work_by(&id, "worker-1", &refuses).unwrap_err();
    assert_eq!(error.code, "suffix_refused_for_test", "{}", error.message);
    assert!(
        error.message.ends_with(&format!(
            "; T landed and is recorded, but the transfer did not end; operation {id}, attempt worker-1, outcome transferred"
        )),
        "{}",
        error.message
    );
    assert_eq!(refuses.runs.get(), 1);
    custody(&lab, &id);
    assert!(journal_of(&lab, &id).suffix.is_some());
    let attempt = last_attempt(&lab);
    assert_eq!(
        (&attempt["code"], &attempt["ended"]),
        (&json!("suffix_refused_for_test"), &json!(false)),
        "{attempt}"
    );
    let completes = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-1", &completes).unwrap();
    assert_eq!(worked["transfer"]["ended"], true, "{worked}");
    ended_by_suffix(&lab, &id);
}

/// DD-009 E7 item 0 amendment 3 P3, `work` with a staged suffix run: the
/// suffix claim takes exactly the stage's attempt at the stage's fence,
/// never the work's own attempt. A stage whose fence is not the journal's
/// next refuses (`actuator_fence_stale`) before anything is claimed or
/// run, and so does a stage once claimed: a lost acknowledgement costs a
/// new stage. Custody stays until a staged run completes and ends the
/// transfer.
#[test]
fn dd009_e7_i8_a_staged_run_claims_exactly_its_stage() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let pending = Runner::new(&lab, Suffix::Pending("evidence-1"));
    lab.work_by(&id, "worker-1", &pending).unwrap();
    let next = journal_of(&lab, &id).fence + 1;
    let objects = lab.objects();
    for stale in [next - 1, next + 1] {
        let runner = Runner::staged(&lab, Suffix::Completes, "stage-1", stale);
        let error = lab.work_by(&id, "worker-2", &runner).unwrap_err();
        assert_eq!(
            error.code, "actuator_fence_stale",
            "{stale}: {}",
            error.message
        );
        assert_eq!(runner.runs.get(), 0, "{stale}");
        assert_eq!(lab.objects(), objects, "{stale}: nothing claimed");
    }
    let staged = Runner::staged(&lab, Suffix::Pending("evidence-2"), "stage-1", next);
    let worked = lab.work_by(&id, "worker-2", &staged).unwrap();
    assert_eq!(
        worked["transfer"]["suffix_pending"], "evidence-2",
        "{worked}"
    );
    let journal = journal_of(&lab, &id);
    assert_eq!(
        (journal.attempt.as_deref(), journal.fence),
        (Some("stage-1"), next)
    );
    custody(&lab, &id);
    let objects = lab.objects();
    let error = lab.work_by(&id, "worker-3", &staged).unwrap_err();
    assert_eq!(error.code, "actuator_fence_stale", "{}", error.message);
    assert_eq!(staged.runs.get(), 1, "a claimed stage never runs again");
    assert_eq!(lab.objects(), objects, "nothing claimed");
    let completes = Runner::staged(&lab, Suffix::Completes, "stage-2", next + 1);
    let worked = lab.work_by(&id, "worker-3", &completes).unwrap();
    assert_eq!(worked["transfer"]["ended"], true, "{worked}");
    assert_eq!(journal_of(&lab, &id).attempt.as_deref(), Some("stage-2"));
    ended_by_suffix(&lab, &id);
}

/// `work`'s staged runs for the W6 handoff test: a requested run is a
/// [`Runner`] staged at `attempt` and `fence`, over the lab's deployments,
/// for `operation`, and its suffix is pending. No suffix flags' run is
/// asked for.
struct Requested<'a> {
    lab: &'a Lab,
    operation: String,
    attempt: &'static str,
    fence: u64,
}

impl<'a> StagedRunners for Requested<'a> {
    type Runner = Runner<'a>;

    fn flagged(
        &self,
        _: &crate::server::tenant_provisioning::suffix_context::StagedSuffix,
        _: &str,
    ) -> Result<(Deployments, Runner<'a>), ApiError> {
        unreachable!("a requested run has no suffix flags")
    }

    fn requested(
        &self,
        requested: &crate::server::tenant_provisioning::suffix_context::RequestedSuffix,
    ) -> Result<(String, Deployments, Runner<'a>), ApiError> {
        assert_eq!((requested.tenant.as_str(), requested.n), (SEEDED, 7));
        Ok((
            self.operation.clone(),
            self.lab.deployments(),
            Runner::staged(
                self.lab,
                Suffix::Pending("evidence-2"),
                self.attempt,
                self.fence,
            ),
        ))
    }
}

/// The W6 review's M21: `work`'s handoff ([`transfer_work`]) runs a
/// requested staged run with the runner its run qualified, on the
/// deployments its invocation connected. That runner claims exactly its
/// stage and runs (its suffix is pending here), and custody stays. The
/// command's own deployments are another lab's, with no such transfer, so
/// work that dropped the runner (`Unqualified`) or ran it there would
/// refuse instead. Decision 41 amendment A: its only stdout line is the
/// drv line, which says T stands landed, journaled and not ended, with the
/// suffix's pending reason, exit 0.
#[test]
fn dd009_w6_work_hands_a_requested_run_its_qualified_runner() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let pending = Runner::new(&lab, Suffix::Pending("evidence-1"));
    lab.work_by(&id, "worker-1", &pending).unwrap();
    let next = journal_of(&lab, &id).fence + 1;
    let requested = crate::server::tenant_provisioning::suffix_context::RequestedSuffix {
        tenant: SEEDED.into(),
        n: 7,
        files: crate::server::tenant_provisioning::trusted_invocation::DrvFiles {
            control_target: "control.json".into(),
            control_key: None,
            object: "control/state.json".into(),
            authority_target: "authority.json".into(),
            authority_key: None,
            evidence_target: "evidence.json".into(),
            evidence_key: None,
        },
    };
    let other = Lab::listed();
    let mut out = Vec::new();
    let worked = transfer_work(
        &other.deployments(),
        Some(&lab.log()),
        TransferWorkSource::Suffix(Box::new(requested)),
        &authority(&lab.target, AUTHORITY),
        "worker-2",
        NOW,
        &Requested {
            lab: &lab,
            operation: id.clone(),
            attempt: "stage-1",
            fence: next,
        },
        &mut out,
    )
    .unwrap();
    assert_eq!(
        worked["transfer"]["suffix_pending"], "evidence-2",
        "{worked}"
    );
    let journal = journal_of(&lab, &id);
    assert_eq!(
        (journal.attempt.as_deref(), journal.fence),
        (Some("stage-1"), next)
    );
    custody(&lab, &id);
    let lines = lines_of(out);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        drv_work_line(&lines[0]),
        json!({
            "attempt": "worker-2", "code": null, "operation_id": id, "outcome": "transferred",
            "schema": "vlite.dd009-drv-work/1", "tenant_id": SEEDED,
            "transfer": {
                "ended": false,
                "epoch": worked["transfer"]["epoch"],
                "journal_recorded": true,
                "phase_two_operation_id": worked["transfer"]["phase_two_operation_id"],
                "receipt_digest": worked["transfer"]["receipt_digest"],
                "suffix_pending": "evidence-2",
            },
        })
    );
}

/// A staged run's runner that is not ready: it never claims or runs.
struct NotReady(transfer::StagedClaim);

impl transfer::SuffixRunner for NotReady {
    fn ready(&self) -> Result<(), ApiError> {
        Err(conflict(
            "suffix_not_ready_for_test",
            "the staged runner is not ready",
        ))
    }

    fn staged(&self) -> Option<&transfer::StagedClaim> {
        Some(&self.0)
    }

    fn run(
        &self,
        _: &Operations,
        _: &Arc<SuffixOwned>,
        _: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        unreachable!("a runner that is not ready never claims")
    }
}

/// DD-009 E7 item 8 (the slices 3-4 review's finding 1): a staged run whose
/// runner refuses readiness refuses with that refusal before anything is
/// swept, claimed or written. It never falls through to steps 1-6 and T.
#[test]
fn dd009_e7_i8_a_staged_run_that_is_not_ready_never_runs_t() {
    let lab = Lab::listed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let not_ready = NotReady(transfer::StagedClaim {
        attempt: "stage-1".into(),
        fence: 1,
    });
    let objects = lab.objects();
    let error = lab.work_by(&id, "worker-1", &not_ready).unwrap_err();
    assert_eq!(error.code, "suffix_not_ready_for_test", "{}", error.message);
    assert_eq!(lab.objects(), objects, "no step 1-6 and no T");
}

/// DD-009 decision 28 with the suffix wired: a headless transfer of a
/// never-routed tenant ends at T and never runs a suffix, even where one
/// may run. Its work ends it (`Transferred`). A headless T that landed but
/// was not recorded is not resumed: a fresh attempt is refused
/// (`actuator_fence_unproven`) with nothing written, and the attempt that
/// sent T records it and ends the transfer.
#[test]
fn dd009_e5w_a_headless_transfer_of_an_unrouted_tenant_never_runs_a_suffix() {
    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let runner = Runner::new(&lab, Suffix::Completes);
    let worked = lab.work_by(&id, "worker-1", &runner).unwrap();
    assert_eq!(worked["transfer"]["ended"], true, "{worked}");
    assert!(matches!(
        lab.terminal(&id),
        Some(TerminalOutcome::Transferred { .. })
    ));
    assert!(journal_of(&lab, &id).suffix.is_none());
    assert_eq!(runner.runs.get(), 0);

    let lab = Lab::headless();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    on_guard_write(
        &lab.target,
        "held",
        refuse_next_put(&lab.control, journal_object(&id)),
    );
    let runner = Runner::new(&lab, Suffix::Completes);
    let error = lab.work_by(&id, "worker-1", &runner).unwrap_err();
    assert_eq!(
        error.code, "operation_store_unavailable",
        "{}",
        error.message
    );
    let objects = lab.objects();
    let error = lab.work_by(&id, "worker-2", &runner).unwrap_err();
    assert_eq!(error.code, "actuator_fence_unproven", "{}", error.message);
    assert_eq!(lab.objects(), objects, "nothing written");
    let worked = lab.work_by(&id, "worker-1", &runner).unwrap();
    assert_eq!(
        (
            &worked["transfer"]["journal_recorded"],
            &worked["transfer"]["ended"]
        ),
        (&json!(true), &json!(true)),
        "{worked}"
    );
    assert!(matches!(
        lab.terminal(&id),
        Some(TerminalOutcome::Transferred { .. })
    ));
    assert!(journal_of(&lab, &id).suffix.is_none());
    assert_eq!(runner.runs.get(), 0);
}

/// DD-009 slice E, E5's driver wired to `work`: over ports whose evidence
/// is pending, the run binds T in the suffix's durable log (`LandedBound`)
/// and stops at the handoff, pending, and the work says so; custody stays.
/// Each resume by another attempt claims the suffix again and binds T under
/// its own fence, so the log grows by one event per claim (bounded:
/// `suffix_capacity`). No T runs and nothing is sealed.
#[test]
fn dd009_e5w_the_driver_keeps_a_pending_suffix_durable() {
    let lab = Lab::managed();
    let report = lab.report(SEEDED).unwrap();
    let id = lab.reserved(&request("transfer-1", SEEDED, &report));
    let worked = lab.work_by(&id, "worker-1", &Driven).unwrap();
    assert_eq!(
        (
            &worked["transfer"]["ended"],
            &worked["transfer"]["suffix_pending"]
        ),
        (&json!(false), &json!("suffix evidence pending")),
        "{worked}"
    );
    custody(&lab, &id);
    let events = |lab: &Lab| {
        lab.deployments()
            .ops
            .read_suffix_events(&id)
            .unwrap()
            .events
            .into_iter()
            .map(|payload| payload.event)
            .collect::<Vec<_>>()
    };
    let logged = events(&lab);
    let [
        contract::SuffixEvent::LandedBound {
            identity: first, ..
        },
    ] = logged.as_slice()
    else {
        panic!("{logged:?}")
    };
    assert_eq!(first.attempt, "worker-1");
    let record = lab.record();
    let worked = lab.work_by(&id, "worker-2", &Driven).unwrap();
    assert_eq!(
        worked["transfer"]["suffix_pending"], "suffix evidence pending",
        "{worked}"
    );
    let logged = events(&lab);
    let [
        contract::SuffixEvent::LandedBound { identity: kept, .. },
        contract::SuffixEvent::LandedBound {
            identity: second, ..
        },
    ] = logged.as_slice()
    else {
        panic!("{logged:?}")
    };
    assert_eq!(kept, first);
    assert_eq!(
        (second.attempt.as_str(), second.fence),
        ("worker-2", first.fence + 1)
    );
    assert_eq!(lab.record(), record, "no T");
    custody(&lab, &id);
}

/// The E6 review's ruling 1: E5's driver composed with K3, E4 and E6
/// through `work`.
#[path = "transfer_composition.rs"]
mod composition;

/// DD-009 decision 41 W6: these verbs in a drv job, over this harness.
#[path = "transfer_requests.rs"]
mod requests;
