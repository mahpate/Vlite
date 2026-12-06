//! DD-009 decision 23(a): the managed transfer of `vlite-server
//! tenant-deployment`, on the lifecycle side. The lifecycle coordinator
//! (`failover_lifecycle`) runs T; this module checks, reserves, binds and
//! cancels the lifecycle operation around it.
//!
//! - `transfer-report --tenant <id>` ([`report`]) reads the target's
//!   authority record once and prints the loss report phase two publishes
//!   from such a read, with the observation's writer profile beside it and
//!   the target fields a transfer request binds. It writes nothing.
//! - `transfer --tenant <id> --request-file <file>`: [`check`] reads the
//!   authority once more and requires the `disposable-v1` marker on exactly
//!   the request's target before anything is written. The operation is then
//!   accepted, [`reserve`] takes the tenant's slot at the target's lifecycle
//!   generation and adds the control-state twin of the marker in the same
//!   compare-and-swap (the decision-23 addendum), and [`bind`] records the
//!   target (CR-S5-L1). The authority is never written.
//! - `work --operation <id>` runs [`work`]: the lifecycle entry point, steps
//!   1-6 to T, then the guard handoff. T is journaled ([`record`]). A
//!   headless transfer (T moved a record with no head) of a never-routed
//!   tenant then ends in the same invocation (decision 28, [`end`]): it
//!   seals `Transferred`, releases the guard and then the slot. A later
//!   `work` by any attempt finishes an end that a failure interrupted
//!   ([`finishable`]), with no claim and no T. Any other transfer keeps its
//!   slot for its suffix (slice E, decision 23(f)). Slice E6: once its
//!   suffix completes, [`end_suffix`] seals it `Succeeded` with its final
//!   route receipt, then releases the guard and then the slot; a later
//!   `work` by any attempt finishes a release that a failure interrupted
//!   ([`finish_suffix`]), with no claim and no T.
//! - [`cancel`]: a transfer is cancelled only while its phase two never
//!   dispatched T ([`check_cancellable`], which the seal runs too), and its
//!   target's guard is fenced before the seal, so the old writer may claim
//!   again.
//!
//! The authority record and the guard live in the target's coordination
//! store, which only the command line connects (`--authority-target-file`,
//! [`Authority`]). So no HTTPS route transfers, and none cancels a transfer
//! (`transfer_cli_only`).
use super::*;
use crate::server::{
    authority::{AuthorityStore, Observed, Record, WriterProfile},
    backup_policy, cloud_backup, cloud_recovery,
    failover::{
        self, Profile,
        operations::phase_two::lifecycle::{
            self, ControlSlots, Stage, TransferRun, Transferred,
            resume::{self, Settle},
            suffix::{ResolvedSuffixCompletion, SuffixResult},
        },
    },
};
use guard::Guards;
use serde_json::{Value, json};

/// A target's coordination store as a transfer verb connected to it: its
/// authority record and lifecycle guard under `prefix`, and the store's
/// identity (`failover_lifecycle::store_id`), so `(store_id, prefix)` names
/// exactly one authority.
pub(super) struct Authority {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    store_id: String,
}

impl Authority {
    /// Connects to the store `--authority-target-file` names, with
    /// `--authority-shared-key-file`, or else the target's managed identity,
    /// never an ambient key (`connect_explicit`). The store ID is derived
    /// from the file's bytes before connecting, so an endpoint whose ID
    /// would not name the location connected to is refused first (review
    /// 69104bc4 F3; a file that does not parse or validate is left to
    /// `connect_explicit` to describe). The file is read again after
    /// connecting and must not have changed, so the ID names the store
    /// connected to. Blocking.
    pub(super) fn connect(
        target: &std::path::Path,
        key: Option<&std::path::Path>,
    ) -> Result<Self, String> {
        let invalid = || {
            "invalid_target: the authority target file could not be read consistently".to_owned()
        };
        let bytes = backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .ok_or_else(invalid)?;
        let store_id = match serde_json::from_slice::<cloud_backup::Target>(&bytes) {
            Ok(parsed) if parsed.validate().is_ok() => Some(
                lifecycle::store_id(&parsed)
                    .map_err(|message| format!("invalid_target: {message}"))?,
            ),
            _ => None,
        };
        let sets = cloud_recovery::connect_explicit(target, key)
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        if backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .as_ref()
            != Some(&bytes)
        {
            return Err(invalid());
        }
        let store_id = store_id.ok_or_else(invalid)?;
        let (store, prefix) = sets.coordination();
        Ok(Self {
            store,
            prefix,
            store_id,
        })
    }

    #[cfg(test)]
    pub(super) fn new(store: Arc<dyn ObjectStore>, prefix: &str, store_id: &str) -> Self {
        Self {
            store,
            prefix: prefix.to_owned(),
            store_id: store_id.to_owned(),
        }
    }

    fn guards(&self) -> Guards {
        Guards::new(self.store.clone(), &self.prefix)
    }

    /// `target`'s authority is this one: the same store and prefix. Two
    /// prefixes in one store are two authorities.
    pub(super) fn names(&self, target: &TargetBinding) -> Result<(), ApiError> {
        if target.authority_store_id == self.store_id && target.authority_prefix == self.prefix {
            Ok(())
        } else {
            Err(binding::target_mismatch())
        }
    }

    /// One validated read of the authority record.
    fn read(&self) -> Result<Observed, ApiError> {
        Ok(AuthorityStore::new(self.store.clone(), self.prefix.clone()).read()?)
    }
}

/// Where the lifecycle transfers recorded in `ops` keep their phase-two
/// journal: beside the operation records, in their store.
pub(super) fn journal(ops: &Operations) -> (Arc<dyn ObjectStore>, String) {
    (ops.store.clone(), format!("{}/failover/", ops.prefix))
}

fn transfer_of(intent: &Intent) -> Result<(&TargetBinding, &TransferAcknowledgement), ApiError> {
    match &intent.payload {
        Payload::Transfer {
            target,
            acknowledgement,
            ..
        } => Ok((target, acknowledgement)),
        _ => Err(state_invalid()),
    }
}

fn not_managed() -> ApiError {
    conflict(
        "transfer_target_not_managed",
        "the target's authority record carries no disposable-v1 marker, so it is not a managed DD-009 target and tenant-deployment transfer refuses it; a legacy target moves with vlite-server failover report and execute",
    )
}

/// DD-009 decision 23(a): a transfer's work and cancel act on its target's
/// coordination store, which only the command line connects.
pub(super) fn cli_only() -> ApiError {
    conflict(
        "transfer_cli_only",
        "a transfer's work and cancel act on its target's coordination store, which only the command line connects: run vlite-server tenant-deployment work or cancel --operation <id> with --authority-target-file naming that store",
    )
}

fn dispatched() -> ApiError {
    conflict(
        "transfer_dispatched",
        "T was dispatched, or may have been, so this transfer can no longer be cancelled: nothing goes back past T; read its status",
    )
}

/// `transfer-report --tenant <id>`: one read of the target's authority, the
/// loss report phase two publishes from such a read (`report_from`, with no
/// diagnostics) and its text, the observation's writer profile (outside the
/// report and its digest), and the target fields of a transfer request that
/// this read and the published control state fix. Writes nothing.
pub(super) fn report(
    objects: &Objects,
    authority: &Authority,
    tenant: &str,
) -> Result<Value, ApiError> {
    reported(objects, authority, tenant).map(|reported| reported.value())
}

/// DD-009 decision 41 amendment A: `transfer-report`'s first stdout line's
/// marker, which is also its JSON's `schema`.
pub(super) const REPORT_MARKER: &str = "vlite.dd009-transfer-report/1";

/// [`report`] as the command line runs it: its line ([`ReportLine`]) goes
/// to `out` first, on every outcome, in campaign-binding's grammar. A line
/// that cannot be written fails a report `internal_error`, so exit 0 means
/// it was written; a refusal keeps its own error. Writes nothing else.
pub(super) fn report_to(
    objects: &Objects,
    authority: &Authority,
    tenant: &str,
    out: &mut dyn std::io::Write,
) -> Result<Value, ApiError> {
    let reported = reported(objects, authority, tenant);
    let line = match &reported {
        Ok(reported) => ReportLine::of(tenant, reported),
        Err(error) => ReportLine::refused(error.code),
    };
    let written = super::campaign_binding::write_line(out, REPORT_MARKER, &line);
    match (reported, written) {
        (Ok(_), Err(error)) => Err(error),
        (reported, _) => reported.map(|reported| reported.value()),
    }
}

/// Writes the line of a `transfer-report` refusal before the verb ran:
/// `code` alone.
pub(super) fn write_refused(out: &mut dyn std::io::Write, code: &str) -> Result<(), ApiError> {
    super::campaign_binding::write_line(out, REPORT_MARKER, &ReportLine::refused(code))
}

/// One `transfer-report` read ([`report`]).
struct Reported {
    report: failover::LossReport,
    text: String,
    profile: &'static str,
    next_step: &'static str,
    target: ReportedTarget,
    tenant: ReportedTenant,
}

/// The target fields a transfer request copies from a report.
#[derive(Serialize)]
struct ReportedTarget {
    authority_prefix: String,
    authority_store_id: String,
    installation_id: String,
    lifecycle_generation: DecimalU64,
    lineage: String,
    scope_id: String,
}

/// The tenant as the published control state shows it.
#[derive(Serialize)]
struct ReportedTenant {
    reserved: bool,
    routed: bool,
}

impl Reported {
    /// The verb's report: what the command line prints after the line.
    fn value(&self) -> Value {
        json!({
            "text": self.text,
            "report": self.report,
            "profile": self.profile,
            "target": self.target,
            "tenant": self.tenant,
            "next_step": self.next_step,
        })
    }
}

/// [`REPORT_MARKER`]'s JSON: one member set on every outcome. A report's
/// `code` is null and its `acknowledgement` is the report's own ID, epoch
/// and revision in a transfer request's form; a refusal's members are null
/// but its `code`.
#[derive(Serialize)]
struct ReportLine<'a> {
    acknowledgement: Option<ReportAcknowledgement<'a>>,
    code: Option<&'a str>,
    profile: Option<&'static str>,
    report: Option<&'a failover::LossReport>,
    schema: &'static str,
    target: Option<&'a ReportedTarget>,
    tenant: Option<&'a ReportedTenant>,
    tenant_id: Option<&'a str>,
}

/// A transfer request's acknowledgement of the report
/// ([`super::TransferAcknowledgement`]).
#[derive(Serialize)]
struct ReportAcknowledgement<'a> {
    expected_epoch: DecimalU64,
    expected_revision: &'a str,
    report_id: &'a str,
}

impl<'a> ReportLine<'a> {
    fn of(tenant: &'a str, reported: &'a Reported) -> Self {
        Self {
            acknowledgement: Some(ReportAcknowledgement {
                expected_epoch: DecimalU64::from(reported.report.epoch),
                expected_revision: &reported.report.revision,
                report_id: &reported.report.report_id,
            }),
            code: None,
            profile: Some(reported.profile),
            report: Some(&reported.report),
            schema: REPORT_MARKER,
            target: Some(&reported.target),
            tenant: Some(&reported.tenant),
            tenant_id: Some(tenant),
        }
    }

    fn refused(code: &'a str) -> Self {
        Self {
            acknowledgement: None,
            code: Some(code),
            profile: None,
            report: None,
            schema: REPORT_MARKER,
            target: None,
            tenant: None,
            tenant_id: None,
        }
    }
}

fn reported(objects: &Objects, authority: &Authority, tenant: &str) -> Result<Reported, ApiError> {
    if !is_hex(tenant, 32) {
        return Err(invalid("--tenant must be a 32-hex tenant ID"));
    }
    let observed = authority.read()?;
    let report = failover::report_from(&observed, None, None)
        .map_err(|_| ApiError::from(crate::server::authority::AuthorityError::Invalid))?;
    let profile = Profile::of(&observed.record);
    let snapshot = objects.read_published()?.map(|(snapshot, _)| snapshot);
    let entry = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.lifecycle(tenant));
    let generation = match entry {
        Some(entry) => entry.generation.checked_add(1).ok_or_else(state_invalid)?,
        None => 1,
    };
    let reserved = matches!(entry.map(|entry| &entry.slot), Some(Slot::Reserved { .. }));
    let routed = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.record_for(tenant).is_some());
    let (name, next_step) = match profile {
        Profile::Managed => (
            "disposable-v1",
            "submit tenant-deployment transfer with this report's report_id, epoch and revision as its acknowledgement and this target, then run tenant-deployment work on it",
        ),
        Profile::Legacy => (
            "legacy",
            "this is not a managed DD-009 target: tenant-deployment transfer refuses it (transfer_target_not_managed); a legacy target moves with vlite-server failover report and execute",
        ),
    };
    Ok(Reported {
        text: report.render_for(profile),
        target: ReportedTarget {
            authority_prefix: authority.prefix.clone(),
            authority_store_id: authority.store_id.clone(),
            installation_id: observed.record.installation_id,
            lifecycle_generation: DecimalU64::from(generation),
            lineage: observed.record.lineage,
            scope_id: observed.record.scope_id,
        },
        report,
        profile: name,
        next_step,
        tenant: ReportedTenant { reserved, routed },
    })
}

/// DD-009 decision 23 addendum: one transfer invocation's single read of
/// its target's authority showed the `disposable-v1` marker on exactly the
/// request's target. Only [`check`] makes one, and the reservation that
/// adds the control-state twin of the marker ([`reserve`]) needs one.
pub(super) struct MarkedTarget {
    tenant: String,
    target: TargetBinding,
}

/// Checks a transfer of `tenant` to `target` against one read of the
/// target's authority, before anything is written: `authority` must be the
/// target's store and prefix, and the record must carry the
/// `disposable-v1` marker (else `transfer_target_not_managed`) and the
/// target's installation, scope and lineage (else
/// `lifecycle_target_mismatch`).
pub(super) fn check(
    authority: &Authority,
    tenant: &str,
    target: &TargetBinding,
) -> Result<MarkedTarget, ApiError> {
    authority.names(target)?;
    let observed = authority.read()?;
    let record = &observed.record;
    if Profile::of(record) != Profile::Managed {
        return Err(not_managed());
    }
    if record.installation_id != target.installation_id
        || record.scope_id != target.scope_id
        || record.lineage != target.lineage
    {
        return Err(binding::target_mismatch());
    }
    Ok(MarkedTarget {
        tenant: tenant.to_owned(),
        target: target.clone(),
    })
}

/// Reserves `intent`'s tenant for its transfer in one control-state
/// compare-and-swap, unless the operation already holds the slot or has
/// ended. The slot must come out at the target's lifecycle generation (else
/// `lifecycle_target_mismatch`), and the same swap adds the tenant's
/// `disposable-v1` twin, which `marked` proves from this invocation's
/// read of the authority (decision-23 addendum). A tenant already marked
/// keeps its bytes; one marked with another profile refuses.
pub(super) fn reserve(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    marked: &MarkedTarget,
    now: u64,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    if marked.tenant != intent.tenant_id || marked.target != *target {
        return Err(state_invalid());
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Ok(());
    }
    lifecycle_cas(
        objects,
        now,
        |snapshot| holds(snapshot, intent).is_some(),
        |current| {
            let next = current.reserve(
                &intent.tenant_id,
                &intent.operation_id,
                Kind::Transfer,
                &intent.request_digest,
            )?;
            if next
                .lifecycle(&intent.tenant_id)
                .map(|entry| DecimalU64::from(entry.generation))
                != Some(target.lifecycle_generation)
            {
                return Err(binding::target_mismatch());
            }
            next.mark_writer_profile(
                &intent.tenant_id,
                &intent.operation_id,
                WriterProfile::DisposableV1,
            )
        },
    )
    .map(drop)
}

/// Records `intent`'s target as its reservation's binding (CR-S5-L1),
/// over the guard of `authority`, unless the operation has ended.
pub(super) fn bind(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Ok(());
    }
    ops.bind_target(
        objects,
        &authority.guards(),
        &intent.tenant_id,
        &intent.operation_id,
        target,
    )
    .map(drop)
}

/// One `work` invocation of the transfer `intent` as actuator `attempt`:
/// the lifecycle entry point (`failover_lifecycle::transfer`) over the
/// production slot port `slots`. `authority` must be the target's.
pub(super) fn work(
    slots: ControlSlots<'_>,
    ops: &Operations,
    authority: &Authority,
    intent: &Intent,
    attempt: &str,
) -> Result<Transferred, ApiError> {
    let (target, acknowledgement) = transfer_of(intent)?;
    authority.names(target)?;
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    lifecycle::transfer(TransferRun {
        slots,
        operations: ops.clone(),
        journal: journal(ops),
        authority: authority.store.clone(),
        store_id: authority.store_id.clone(),
        tenant: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        principal: intent.principal.clone(),
        attempt: attempt.to_owned(),
        target: target.clone(),
        acknowledgement: acknowledgement.clone(),
    })
}

/// The operation-journal action that records T of the transfer `intent`:
/// its target's authority (`authority:<store id>/<prefix>`, the one
/// [`Authority::names`] admits) and its phase-two operation `phase_two`.
fn t_action(intent: &Intent, phase_two: &str) -> Result<Action, ApiError> {
    let (target, _) = transfer_of(intent)?;
    Ok(Action {
        resource: format!(
            "authority:{}/{}",
            target.authority_store_id, target.authority_prefix
        ),
        operation: "transfer".to_owned(),
        request_digest: phase_two.to_owned(),
        destructive: true,
    })
}

/// Records T in the transfer's operation journal, settled with its receipt
/// digest: one step of the attempt that claimed it, fenced, naming the
/// authority and the phase-two operation ([`t_action`]). A retry finds it
/// settled.
pub(super) fn record(
    ops: &Operations,
    intent: &Intent,
    transferred: &Transferred,
) -> Result<(), ApiError> {
    let action = t_action(intent, &transferred.phase_two_id)?;
    let sequence = match ops.record_fenced(&intent.operation_id, &transferred.fence, &action)? {
        Decision::Dispatch(sequence) | Decision::Reconcile(sequence) => sequence,
        Decision::Settled(_) => return Ok(()),
    };
    ops.settle_fenced(
        &intent.operation_id,
        &transferred.fence,
        sequence,
        &transferred.receipt,
    )
}

/// Where the transfer `intent`'s phase two stands, read from its journal
/// only (`failover_lifecycle::stage`).
pub(super) fn stage(ops: &Operations, intent: &Intent) -> Result<Stage, ApiError> {
    let (target, _) = transfer_of(intent)?;
    let (store, prefix) = journal(ops);
    lifecycle::stage(
        store,
        &prefix,
        &intent.principal,
        &intent.operation_id,
        target,
    )
}

/// The transfer `intent`'s phase two for the CLI status (read-only), or
/// `None` for another kind.
pub(super) fn view(ops: &Operations, intent: &Intent) -> Result<Option<Value>, ApiError> {
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Ok(None);
    };
    let (store, prefix) = journal(ops);
    lifecycle::view(
        store,
        &prefix,
        &intent.principal,
        &intent.operation_id,
        target,
    )
    .map(Some)
}

/// DD-009 decision 28: T of a transfer, landed and sealed, as one read of
/// its phase two found it ([`landed`], or [`settle_landed`] after settling
/// it): the lifecycle operation, the lifecycle generation its target binds,
/// its phase-two operation, the epoch T moved to, the transfer receipt (the
/// SHA-256 of the exact sealed `TransferPrepared` bytes), whether T was
/// headless (the record it moved had no head, decision 23(c)), and T's
/// candidate record. Only that read makes one ([`minted`]), and it is
/// neither stored nor deserialized, so the seal and the release each act
/// on a read of their own.
#[derive(Debug)]
pub(in crate::server) struct TransferLanded {
    operation_id: String,
    lifecycle_generation: DecimalU64,
    phase_two_id: String,
    epoch: u64,
    receipt: String,
    headless: bool,
    record: Record,
}

impl TransferLanded {
    pub(in crate::server) fn operation_id(&self) -> &str {
        &self.operation_id
    }

    pub(in crate::server) fn lifecycle_generation(&self) -> DecimalU64 {
        self.lifecycle_generation
    }

    pub(in crate::server) fn receipt(&self) -> &str {
        &self.receipt
    }

    pub(in crate::server) fn phase_two_id(&self) -> &str {
        &self.phase_two_id
    }

    pub(in crate::server) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// T moved a record with no head: a headless transfer, which ends at T
    /// when its tenant is unrouted (decision 23(c)). A transfer with a
    /// head keeps its slot until its suffix completes (decision 23(f)).
    pub(in crate::server) fn headless(&self) -> bool {
        self.headless
    }

    /// T's candidate record: E+1, its base frozen, no writer. Step 7 binds
    /// to this record, never to T's version, which a barrier may retire.
    pub(in crate::server) fn record(&self) -> &Record {
        &self.record
    }
}

/// The one constructor of [`TransferLanded`]: `Some` for a phase two read
/// back sealed (`Stage::Landed`, which only the read of the sealed record
/// makes), `None` for any other stage.
fn minted(intent: &Intent, stage: Stage) -> Result<Option<TransferLanded>, ApiError> {
    let (target, _) = transfer_of(intent)?;
    let Stage::Landed {
        epoch,
        receipt,
        headless,
        record,
    } = stage
    else {
        return Ok(None);
    };
    Ok(Some(TransferLanded {
        operation_id: intent.operation_id.clone(),
        lifecycle_generation: target.lifecycle_generation,
        phase_two_id: lifecycle::phase_two_id(&intent.principal, &intent.operation_id, target)?,
        epoch,
        receipt,
        headless,
        record: *record,
    }))
}

/// DD-009 decision 28: reads the transfer `intent`'s phase two now
/// ([`stage`]): `Some` once T landed and is sealed; `None` while no
/// phase-two operation exists, T was never dispatched, or it was
/// dispatched and is not settled. A history that cannot be settled
/// refuses.
pub(super) fn landed(
    ops: &Operations,
    intent: &Intent,
) -> Result<Option<TransferLanded>, ApiError> {
    minted(intent, stage(ops, intent)?)
}

/// DD-009 decision 23(e), slice E (E2): [`landed`] for a resumer, which
/// settles a dispatched T first, so a T whose attempt ended before sealing
/// it still yields its `TransferLanded`. The phase two is settled read-only
/// over the target's authority `authority` (`failover_lifecycle::resume`):
/// sealed `TransferPrepared` only on G4's exact `Landed`, with the
/// reservation claim, the tenant's slot and the guard (by this operation,
/// with no fence) checked, then read back. `None` while no phase-two
/// operation exists or T was never dispatched. A dispatched T that is not
/// settled yet refuses `transfer_indeterminate`; one that did not land, or
/// that the authority moved past, refuses `transfer_refused`; neither is
/// sealed. It never reserves, reports, acknowledges, prepares, dispatches,
/// retires a version or issues T, and grants nothing: the suffix claims
/// with the `TransferLanded` it returns (E1).
pub(super) fn settle_landed(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
) -> Result<Option<TransferLanded>, ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    let (store, prefix) = journal(ops);
    let stage = resume::settle(Settle {
        slots: ControlSlots::new(objects, ops),
        journal: (store, prefix),
        authority: authority.store.clone(),
        store_id: authority.store_id.clone(),
        tenant: intent.tenant_id.clone(),
        principal: intent.principal.clone(),
        operation_id: intent.operation_id.clone(),
        target: target.clone(),
    })?;
    minted(intent, stage)
}

/// Whether `journal`, the transfer `intent`'s operation journal, records
/// its T settled with `receipt`: the step [`record`] writes.
pub(super) fn journaled(
    intent: &Intent,
    journal: &Journal,
    receipt: &str,
) -> Result<bool, ApiError> {
    let (target, _) = transfer_of(intent)?;
    let phase_two = lifecycle::phase_two_id(&intent.principal, &intent.operation_id, target)?;
    let action = t_action(intent, &phase_two)?;
    let settled = StepOutcome::Settled {
        observed: receipt.to_owned(),
    };
    Ok(journal
        .steps
        .iter()
        .any(|step| step.action == action && step.outcome == settled))
}

/// DD-009 decision 28: T of the transfer `intent` when `work` may end the
/// transfer with no claim and no T ([`end`]): the tenant is unrouted, the
/// operation holds its slot for this uncancelled transfer with no receipt,
/// its phase two shows T landed (read now) and headless, and its operation
/// journal records T settled with that receipt. `None` otherwise: before
/// T; a routed tenant's transfer or one with a head (its slot stays held
/// for the suffix, slice E: decision 23(f)); an ended or cancelled one; or
/// one whose T is not journaled (the attempt that sent T failed before
/// recording it; only that attempt can record it, so the slot stays held
/// until decision 23(e)'s resume settles it).
pub(super) fn finishable(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
) -> Result<Option<TransferLanded>, ApiError> {
    let (snapshot, _) = objects.read()?;
    let held = matches!(
        holds(&snapshot, intent),
        Some(Slot::Reserved {
            kind: Kind::Transfer,
            cancellation_requested: false,
            receipt: None,
            ..
        })
    );
    if !held || snapshot.record_for(&intent.tenant_id).is_some() {
        return Ok(None);
    }
    let Some(landed) = landed(ops, intent)?.filter(TransferLanded::headless) else {
        return Ok(None);
    };
    let journal = ops.journal(&intent.operation_id)?;
    Ok(journaled(intent, &journal, landed.receipt())?.then_some(landed))
}

/// DD-009 decision 28: ends the headless transfer `intent` once its T
/// landed, in this order, each step idempotent: seals `Transferred` (the
/// seal reads T again and requires it headless and the tenant unrouted),
/// ends custody by releasing this operation's guard on the target (`WriteEnabled` to
/// `Released`: the next transfer's `bind_target` admits only an absent or
/// released guard, while `check_write_enable` refuses only `Held`, so the
/// successor keeps writing), and only then releases the slot (the release
/// reads T once more). The guard is released by tenant and operation: a
/// guard another operation holds is never touched, its release refuses
/// (`lifecycle_guard_held`) and the slot stays held. `authority` must be
/// the target's.
pub(super) fn end(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    now: u64,
) -> Result<Sealed, ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    let (snapshot, _) = objects.read()?;
    let sealed = ops.seal(intent, &snapshot, now)?;
    if !matches!(sealed.outcome(), TerminalOutcome::Transferred { .. }) {
        return Err(conflict(
            "operation_terminal_conflict",
            "a different terminal record is already sealed",
        ));
    }
    authority
        .guards()
        .release(&intent.tenant_id, &intent.operation_id)?;
    ops.release(objects, intent, now)
}

/// DD-009 slice E, E6 (decision 23(f); rulings D4 and D8): ends the
/// transfer `intent` whose suffix `owned` resolved `completion`, in this
/// order, each step idempotent: seals it `Succeeded` with its slot's final
/// route receipt ([`Operations::seal_transfer_suffix`]: the completion
/// manifest, `SealPrepared`, the suffix's close, then the terminal record),
/// then releases this operation's guard and then the slot
/// ([`finish_suffix`]). `authority` must be the target's.
pub(super) fn end_suffix(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    owned: &suffix_journal::SuffixOwned,
    completion: &ResolvedSuffixCompletion,
    now: u64,
) -> Result<Sealed, ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    let (snapshot, _) = objects.read()?;
    ops.seal_transfer_suffix(intent, owned, completion, &snapshot, now)?;
    finish_suffix(ops, objects, authority, intent, now)
}

/// DD-009 slice E, E6 (ruling D8): finishes the transfer `intent` once its
/// suffix closed, by any attempt and with no claim and no T: the terminal
/// record (recreated from the manifest its seal froze if the attempt that
/// closed the suffix stopped before writing it; [`Operations::sealed_suffix`]),
/// then this operation's guard (`WriteEnabled` to `Released`, by tenant and
/// operation: a guard another operation holds is never touched, and its
/// release refuses `lifecycle_guard_held`), then the slot, only from that
/// exact terminal ([`Operations::release_suffix`]). The slot stays held
/// until the guard is released. `authority` must be the target's.
pub(super) fn finish_suffix(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    now: u64,
) -> Result<Sealed, ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    ops.sealed_suffix(intent)?;
    authority
        .guards()
        .release(&intent.tenant_id, &intent.operation_id)?;
    ops.release_suffix(objects, intent, now)
}

/// DD-009 slice E: what runs a transfer's suffix (steps 7-10) for `work`
/// once T landed: E5's driver over its ports. Production has none yet
/// ([`Unqualified`], ruling D9).
pub(super) trait SuffixRunner {
    /// Refuses when no suffix may run here, before anything is claimed.
    fn ready(&self) -> Result<(), ApiError>;
    /// The staged claim this run takes (item 0 amendment 3 P3), or `None`
    /// to claim as the `work` attempt (slice E's claim, which settles its
    /// own lost acknowledgement). The qualified runner always has one.
    fn staged(&self) -> Option<&StagedClaim> {
        None
    }
    /// Runs the suffix `owned`, claimed over `landed`, to where it stands:
    /// `Pending` keeps custody, and only `Complete` ends the transfer. T
    /// and the grant are shared with the runner, which may bind them to its
    /// invocation (`TrustedInvocation::claimed_shared`), never copied.
    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<suffix_journal::SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError>;
}

/// DD-009 E7 item 0 amendment 3 P3: the claim a staged suffix run takes,
/// exactly the attempt and fence `transfer-stage` printed
/// (`Operations::claim_staged_suffix`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StagedClaim {
    pub attempt: String,
    pub fence: u64,
}

/// Production (ruling D9): no suffix runs until S2 slice C, S3 B2, the
/// trusted CR-S4-1 producer, measured capacity and S7 process evidence
/// exist. It refuses (`qualification_missing`) before anything is claimed,
/// so a transfer with steps after T keeps its slot, its reservation and the
/// guard (custody).
pub(super) struct Unqualified;

impl SuffixRunner for Unqualified {
    fn ready(&self) -> Result<(), ApiError> {
        Err(unqualified())
    }

    fn run(
        &self,
        _: &Operations,
        _: &Arc<suffix_journal::SuffixOwned>,
        _: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        Err(unqualified())
    }
}

fn unqualified() -> ApiError {
    conflict(
        "qualification_missing",
        "the steps after T have no accepted qualification evidence yet (DD-009 ruling D9), so they do not run: the slot, the reservation and the guard stay held",
    )
}

/// Where the suffix of a transfer stands after one `work` ran it
/// ([`suffix`]).
#[derive(Debug, PartialEq, Eq)]
pub(super) enum SuffixRun {
    /// It completed and the transfer ended ([`end_suffix`]).
    Ended,
    /// It is pending for this reason, and custody stays.
    Pending(&'static str),
}

/// DD-009 decision 28: whether the transfer `intent`, whose T `landed`,
/// ends at T with no suffix: T moved a record with no head and the tenant
/// was never routed. `claim_suffix` refuses such a transfer
/// (`suffix_headless`).
fn ends_at_t(
    objects: &Objects,
    intent: &Intent,
    landed: &TransferLanded,
) -> Result<bool, ApiError> {
    if !landed.headless() {
        return Ok(false);
    }
    let (snapshot, _) = objects.read()?;
    Ok(snapshot.record_for(&intent.tenant_id).is_none())
}

/// DD-009 slice E (ruling D1 C): T of the transfer `intent` when `work`
/// resumes its suffix with no step 1-6 and no T, by any attempt and with no
/// proof that the attempt that sent T stopped. That needs a `runner` that
/// may run a suffix, and T landed: sealed and read back (the [`landed`]
/// read), or dispatched and settled to G4's exact `Landed`
/// ([`settle_landed`], whose refusals pass through), in a transfer that
/// does not end at T ([`ends_at_t`]). `None` before T, for a headless
/// transfer of an unrouted tenant (decision 28 ends it), and always where
/// no suffix runs (production, ruling D9), so `work` runs the lifecycle
/// entry point ([`work`]) as before. A staged run whose runner refuses
/// readiness refuses with it instead: it never runs steps 1-6 or T.
pub(super) fn resumable(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    runner: &dyn SuffixRunner,
) -> Result<Option<TransferLanded>, ApiError> {
    if let Err(error) = runner.ready() {
        // A staged run is for its stage's suffix alone: it never falls
        // through to steps 1-6 and T (the slices 3-4 review's finding 1).
        if runner.staged().is_some() {
            return Err(error);
        }
        return Ok(None);
    }
    let found = match stage(ops, intent)? {
        Stage::Dispatched => settle_landed(ops, objects, authority, intent)?,
        stage => minted(intent, stage)?,
    };
    match found {
        Some(found) if !ends_at_t(objects, intent, &found)? => Ok(Some(found)),
        _ => Ok(None),
    }
}

/// DD-009 E7 (item 0 amendment 3 P3): the suffix-live stage of a transfer,
/// which `transfer-stage` prints: the reservation claim T ran under, by
/// its name, with its exact bytes and ETag, and the fence the next suffix
/// claim takes.
pub(super) struct SuffixStage {
    pub name: String,
    pub etag: String,
    pub bytes: Vec<u8>,
    pub fence: u64,
}

/// A reservation claim is a small JSON record; anything larger is not one.
const MAX_STAGE_CLAIM: u64 = 64 * 1024;

/// 409: T of the transfer has not landed and been sealed.
pub(super) fn not_landed() -> ApiError {
    conflict(
        "transfer_not_landed",
        "T has not landed and been sealed, so the transfer has no suffix stage yet: run work --operation <id> first",
    )
}

fn stage_changed() -> ApiError {
    conflict(
        "transfer_refused",
        "the reservation claim T ran under vanished or changed while it was read; nothing was printed",
    )
}

fn stage_unreadable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "transfer_indeterminate",
        "the reservation claim T ran under could not be read now; nothing was printed; retry",
    )
}

/// 422: the operation is not a transfer, so it has no suffix stage.
pub(super) fn not_a_transfer() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "not_a_transfer",
        "the operation is not a transfer, so it has no suffix to stage",
    )
}

/// DD-009 E7 (item 0 amendment 3 P3): the suffix-live stage of the
/// transfer `intent`, read-only, in this order:
/// - a transfer (else 422 `not_a_transfer`) that has not ended (else 409
///   `operation_terminal`);
/// - T landed and sealed (the [`landed`] read; else 409
///   `transfer_not_landed`), in a transfer that does not end at T
///   ([`ends_at_t`]);
/// - the reservation T ran under (`resolve_suffix_reservation`);
/// - its retained claim's exact bytes and ETag, read through the operation
///   records' store, which holds the phase-two journal ([`journal`]): 409
///   `transfer_refused` if it vanished, 503 `transfer_indeterminate` if it
///   cannot be read now;
/// - the reservation resolved again, so the bytes are of a claim that
///   still names it;
/// - the predecessor's fence plus one, which the next suffix claim takes.
///
/// `authority` must be the target's. Writes nothing.
pub(super) fn suffix_stage(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
) -> Result<SuffixStage, ApiError> {
    use crate::server::failover::operations::phase_two::reservation_context::resolve_suffix_reservation;
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(not_a_transfer());
    };
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(super::ended());
    }
    authority.names(target)?;
    let landed = landed(ops, intent)?.ok_or_else(not_landed)?;
    if ends_at_t(objects, intent, &landed)? {
        return Err(conflict(
            "suffix_headless",
            "the unrouted headless transfer ends at T",
        ));
    }
    let resolve = || {
        resolve_suffix_reservation(
            journal(ops),
            landed.phase_two_id(),
            target,
            landed.receipt(),
        )
    };
    let reservation = resolve()?;
    let blob = match ops.store.get(reservation.reservation_id(), MAX_STAGE_CLAIM) {
        Ok(blob) => blob,
        Err(StoreError::NotFound) => return Err(stage_changed()),
        Err(_) => return Err(stage_unreadable()),
    };
    // Resolved again after the read: the claim read must still hold, the
    // sealed reservation with no newer generation. The sealed record that
    // names it is pinned by T's receipt, so the reservation cannot differ.
    resolve()?;
    let fence = ops
        .suffix_predecessor(&intent.operation_id)?
        .fence()
        .checked_add(1)
        .ok_or_else(state_invalid)?;
    Ok(SuffixStage {
        name: reservation.reservation_id().to_owned(),
        etag: blob.etag,
        bytes: blob.bytes,
        fence,
    })
}

/// DD-009 slice E: the suffix (steps 7-10) of the transfer `intent` after
/// T, which `work` runs as actuator `attempt`, in this order: T read again
/// (the [`landed`] read: the suffix binds to its sealed bytes); `None`,
/// with nothing claimed, for a transfer that ends at T ([`ends_at_t`],
/// decision 28); `runner`'s readiness, which production refuses
/// (`qualification_missing`, ruling D9) before anything is claimed; the
/// suffix claim from the predecessor fence read now: `runner`'s staged
/// claim when it has one (`Operations::claim_staged_suffix`, item 0
/// amendment 3 P3), else by any attempt (`Operations::claim_suffix`,
/// ruling D1 C); the run; then, once it completes, the end
/// ([`end_suffix`]: sealed `Succeeded`, then the guard and then the slot
/// released). A pending or refused suffix keeps custody: the slot, the
/// reservation and the guard. `authority` must be the target's.
pub(super) fn suffix(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    attempt: &str,
    runner: &dyn SuffixRunner,
    now: u64,
) -> Result<Option<SuffixRun>, ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    let landed = Arc::new(landed(ops, intent)?.ok_or_else(state_invalid)?);
    if ends_at_t(objects, intent, &landed)? {
        return Ok(None);
    }
    runner.ready()?;
    let predecessor = ops.suffix_predecessor(&intent.operation_id)?;
    let owned = Arc::new(match runner.staged() {
        Some(staged) => ops.claim_staged_suffix(
            objects,
            intent,
            &staged.attempt,
            staged.fence,
            &landed,
            &predecessor,
        )?,
        None => ops.claim_suffix(objects, intent, attempt, &landed, &predecessor)?,
    });
    match runner.run(ops, &owned, &landed)? {
        SuffixResult::Pending(pending) => Ok(Some(SuffixRun::Pending(pending.reason))),
        SuffixResult::Complete(completion) => {
            end_suffix(ops, objects, authority, intent, &owned, &completion, now)?;
            Ok(Some(SuffixRun::Ended))
        }
    }
}

/// DD-009 decision 23(a) (review 69104bc4 F2): whether no T of the
/// transfer `intent` can follow once its phase two showed no dispatch to
/// `attempt`, read after `attempt` stopped. Only the attempt that claimed
/// the operation can dispatch T (OD-002), so none can when `attempt` is
/// that claimant (it refused and stopped), or once the operation is sealed
/// `Cancelled` (sealed only after a read that followed the cancellation
/// request showed no dispatch, so a later dispatch's owner check refuses;
/// a released slot implies a sealed terminal). Otherwise the claimant may
/// still dispatch T: a sample showing no dispatch proves nothing while it
/// may act, and neither does a record that cannot be read.
pub(super) fn no_t_follows(ops: &Operations, intent: &Intent, attempt: &str) -> bool {
    let id = &intent.operation_id;
    matches!(
        ops.terminal(id),
        Ok(Some(Terminal {
            outcome: TerminalOutcome::Cancelled,
            ..
        }))
    ) || ops
        .journal(id)
        .is_ok_and(|journal| journal.attempt.as_deref() == Some(attempt))
}

/// DD-009 decision 23(a): a transfer seals `Cancelled` only while its phase
/// two never dispatched T (decision 13: nothing goes back past T). Every
/// other kind passes.
pub(super) fn check_cancellable(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    if intent.kind() != Kind::Transfer {
        return Ok(());
    }
    if stage(ops, intent)?.dispatched() {
        return Err(dispatched());
    }
    Ok(())
}

/// DD-009 decision 23(a): cancels the transfer `intent` from the command
/// line. Its phase two must not show a dispatch before cancellation is
/// requested, nor when read again after the request. A dispatch journals
/// `Reconciling` before its last owner check, which now refuses, so one
/// that the second read does not show can no longer land T. Then the
/// target's guard is fenced (the operation's hold is released, or its
/// bound version superseded), so the old writer can claim again, and the
/// operation is sealed (the seal reads the phase two again) and its slot
/// released. A transfer that sealed `Cancelled` before completes its fence
/// and release; any other ending refuses.
pub(super) fn cancel(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    now: u64,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    match ops.terminal(&intent.operation_id)? {
        Some(Terminal {
            outcome: TerminalOutcome::Cancelled,
            ..
        }) => {}
        Some(_) => return Err(ended()),
        None => {
            check_cancellable(ops, intent)?;
            request_cancel(ops, objects, intent, now)?;
            check_cancellable(ops, intent)?;
        }
    }
    if let Some(binding) = ops.binding(&intent.operation_id)? {
        authority.guards().fence(
            &intent.tenant_id,
            &intent.operation_id,
            binding.guard_bound.as_deref(),
        )?;
    }
    ops.release(objects, intent, now).map(drop)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use cloud_backup::AuthMode::{EmulatorSharedKey, ManagedIdentity};

    fn target(
        account: &str,
        coordination: Option<&str>,
        endpoint: Option<&str>,
        auth: cloud_backup::AuthMode,
    ) -> cloud_backup::Target {
        cloud_backup::Target {
            account: account.into(),
            container: "vlite-data".into(),
            coordination_container: coordination.map(Into::into),
            prefix: "tenants/a/".into(),
            endpoint: endpoint.map(Into::into),
            auth,
            client_id: None,
        }
    }

    /// DD-009 decision 23(a), condition 1: one coordination store has one
    /// ID: lower-case scheme and host, no default port, no trailing slash,
    /// and the account's public endpoint when the target names none.
    #[test]
    fn dd009_a_coordination_store_has_one_canonical_id() {
        let public = "https://vlitetarget.blob.core.windows.net";
        let emulator = "http://localhost:10000/devstoreaccount1";
        for (target, id) in [
            (
                target("vlitetarget", Some("vlite-coord"), None, ManagedIdentity),
                format!("{public}/vlite-coord"),
            ),
            (
                target(
                    "vlitetarget",
                    Some("vlite-coord"),
                    Some("https://vlitetarget.blob.core.windows.net/"),
                    ManagedIdentity,
                ),
                format!("{public}/vlite-coord"),
            ),
            (
                target("vlitetarget", None, None, ManagedIdentity),
                format!("{public}/vlite-data"),
            ),
            (
                target(
                    "devstoreaccount1",
                    Some("coord"),
                    Some("HTTP://LocalHost:10000/devstoreaccount1/"),
                    EmulatorSharedKey,
                ),
                format!("{emulator}/coord"),
            ),
            (
                target(
                    "devstoreaccount1",
                    Some("coord"),
                    Some("http://127.0.0.1:80/devstoreaccount1"),
                    EmulatorSharedKey,
                ),
                "http://127.0.0.1/devstoreaccount1/coord".to_owned(),
            ),
        ] {
            assert_eq!(lifecycle::store_id(&target).unwrap(), id, "{target:?}");
        }
        for endpoint in [
            "http://localhost:10000/devstoreaccount1\\",
            "http://localhost:10000/devstoreaccount1/\\",
            "http://localhost:10000/devstoreaccount1 ",
        ] {
            let target = target(
                "devstoreaccount1",
                Some("coord"),
                Some(endpoint),
                EmulatorSharedKey,
            );
            assert_eq!(
                lifecycle::store_id(&target).unwrap_err(),
                "the authority endpoint does not name one path: write it as http://localhost:10000/devstoreaccount1",
                "{endpoint:?}"
            );
        }
    }

    /// DD-009 decision 23(a), condition 1: a transfer verb connects exactly
    /// the target file it is given, through `connect_explicit`: managed
    /// identity, or the given key for an emulator target, never an ambient
    /// one. The coordination prefix is the target's, beside the store ID.
    #[test]
    fn dd009_a_transfer_verb_connects_only_the_target_file_it_is_given() {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, value: Value| {
            let path = directory.path().join(name);
            std::fs::write(&path, value.to_string()).unwrap();
            path
        };
        let managed = write(
            "managed.json",
            json!({"account": "vlitetarget", "container": "vlite-data",
                "coordination_container": "vlite-coord", "prefix": "tenants/a/"}),
        );
        let emulator = write(
            "emulator.json",
            json!({"account": "devstoreaccount1", "container": "vlite-data",
                "coordination_container": "coord", "prefix": "p/",
                "endpoint": "HTTP://LocalHost:10000/devstoreaccount1/",
                "auth": "emulator_shared_key"}),
        );
        let key = directory.path().join("key");
        std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
        let connected = Authority::connect(&managed, None).unwrap();
        assert_eq!(
            (connected.store_id.as_str(), connected.prefix.as_str()),
            (
                "https://vlitetarget.blob.core.windows.net/vlite-coord",
                "tenants/a/"
            )
        );
        let connected = Authority::connect(&emulator, Some(&key)).unwrap();
        assert_eq!(
            (connected.store_id.as_str(), connected.prefix.as_str()),
            ("http://localhost:10000/devstoreaccount1/coord", "p/")
        );
        assert!(Authority::connect(&managed, Some(&key)).is_err());
        assert!(Authority::connect(&emulator, None).is_err());
        let error = Authority::connect(&directory.path().join("missing.json"), None)
            .err()
            .unwrap();
        assert!(error.starts_with("invalid_target"), "{error}");
    }

    /// A loopback blob endpoint: answers every request `404` and keeps its
    /// request line in `lines`, until `stop` is set. The W6 request tests
    /// (`admin::tests`) use it too.
    pub(in crate::server::tenant_provisioning) fn not_found(
        listener: std::net::TcpListener,
        lines: &std::sync::Mutex<Vec<String>>,
        stop: &std::sync::atomic::AtomicBool,
    ) {
        use std::io::{BufRead, BufReader, Write};
        listener.set_nonblocking(true).unwrap();
        while !stop.load(std::sync::atomic::Ordering::SeqCst) {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    lines.lock().unwrap().push(line.trim_end().to_owned());
                    let mut header = String::from("-");
                    while !(header == "\r\n" || header.is_empty()) {
                        header.clear();
                        reader.read_line(&mut header).unwrap();
                    }
                    (&stream)
                        .write_all(
                            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                        )
                        .unwrap();
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    /// Sets its flag when dropped, so a failed assertion still stops the
    /// endpoint thread a scope waits for.
    pub(in crate::server::tenant_provisioning) struct Stop<'a>(
        pub(in crate::server::tenant_provisioning) &'a std::sync::atomic::AtomicBool,
    );

    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Review 69104bc4 F3, end to end: the store ID names exactly the path
    /// a transfer verb's connection reads. Spellings of one emulator
    /// endpoint that reach one path (a final slash, an upper-case scheme, a
    /// dot segment) connect with one ID, and the authority read goes to
    /// that ID's path, then the prefix and `authority.json`. Spellings that
    /// would reach another path than their ID names (a final backslash,
    /// slash and backslash, or space) are refused before any request.
    #[test]
    fn dd009_the_store_id_names_the_path_the_connection_reads() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let (lines, stop) = (
            std::sync::Mutex::new(Vec::new()),
            std::sync::atomic::AtomicBool::new(false),
        );
        let directory = tempfile::tempdir().unwrap();
        let key = directory.path().join("key");
        std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
        let canonical = format!("http://{host}/devstoreaccount1");
        let id = format!("{canonical}/coord");
        let read = "GET /devstoreaccount1/coord/p/authority.json HTTP/1.1".to_owned();
        std::thread::scope(|scope| {
            let _stop = Stop(&stop);
            scope.spawn(|| not_found(listener, &lines, &stop));
            for (endpoint, one_path) in [
                (canonical.clone(), true),
                (format!("{canonical}/"), true),
                (format!("HTTP://{host}/devstoreaccount1"), true),
                (format!("http://{host}/x/../devstoreaccount1"), true),
                (format!("{canonical}\\"), false),
                (format!("{canonical}/\\"), false),
                (format!("{canonical} "), false),
            ] {
                let path = directory.path().join("target.json");
                std::fs::write(
                    &path,
                    json!({"account": "devstoreaccount1", "container": "vlite-data",
                        "coordination_container": "coord", "prefix": "p/",
                        "endpoint": endpoint, "auth": "emulator_shared_key"})
                    .to_string(),
                )
                .unwrap();
                let before = lines.lock().unwrap().len();
                match Authority::connect(&path, Some(&key)) {
                    Ok(authority) => {
                        assert!(one_path, "{endpoint:?} connected");
                        assert_eq!(authority.store_id, id, "{endpoint:?}");
                        let _ = authority.read();
                        let sent = lines.lock().unwrap()[before..].to_vec();
                        assert!(
                            !sent.is_empty() && sent.iter().all(|line| *line == read),
                            "{endpoint:?}: {sent:?}"
                        );
                    }
                    Err(error) => {
                        assert!(!one_path, "{endpoint:?}: {error}");
                        assert_eq!(
                            error,
                            format!(
                                "invalid_target: the authority endpoint does not name one path: write it as {canonical}"
                            ),
                            "{endpoint:?}"
                        );
                        assert_eq!(lines.lock().unwrap().len(), before, "{endpoint:?}");
                    }
                }
            }
        });
    }
}
