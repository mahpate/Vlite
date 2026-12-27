//! First writer handoff under the encrypted create's original reservation.
use super::*;
use crate::server::{
    authority::WriterProfile,
    backup_policy::Admitted,
    cloud_backup::{RESTORE_SPACE_MARGIN, Sets, Target, archive::RestorePlan},
    failover::{
        self, LossReport,
        operations::phase_two::lifecycle::{self, Stage, TransferRun, Transferred},
    },
    serve_mode::unix_ms,
    writer_authority::ClaimedAttempt,
    writer_authority::image::{self, capacity::CapacityFile, membership::Membership},
};
use bootstrap::{Publish, PublishReceipt};

mod activation;
mod deployment;
mod local_transfer;
mod probe;
pub(in crate::server::tenant_provisioning) use activation::{Candidate, Installed};
pub(in crate::server::tenant_provisioning) use deployment::Admission;
pub(in crate::server::tenant_provisioning) use local_transfer::{
    DecisionFile, DecisionKind, LocalTransfer,
};
pub(in crate::server::tenant_provisioning) use probe::Probe;

const BOOTSTRAP: &str = "seed-bootstrap";
const TRANSFER: &str = "seed-bootstrap-transfer";
const APPROVAL: &str = "successor-approval.json";
const INITIALIZATION: &str = "successor-pending-initialization.json";

pub(in crate::server::tenant_provisioning) fn initialization_unused(
    ops: &Operations,
    op: &str,
) -> Result<bool, ApiError> {
    Ok(ops.get(&ops.name(op, INITIALIZATION))?.is_none())
}

pub(in crate::server::tenant_provisioning) fn delivery_started(
    ops: &Operations,
    op: &str,
) -> Result<bool, ApiError> {
    Ok(ops
        .get(&ops.name(op, delivery::SUCCESSOR_INTENT))?
        .is_some())
}

pub(in crate::server::tenant_provisioning) fn confirmed_delivery(
    ops: &Operations,
    create: &Intent,
) -> Result<(String, String), ApiError> {
    let reviewed = deployment::Reviewed::load(ops, create)?;
    reviewed.delivery_binding(ops, create)
}

/// The total ephemeral storage ACA documents for a Consumption replica,
/// which its EmptyDir volumes share with the container, for each exact
/// supported writer or reader size. Any other size fails closed.
const CONSUMPTION: [(f64, &str, u64); 4] = [
    (0.25, "0.5Gi", 1 << 30),
    (0.5, "1Gi", 2 << 30),
    (1.0, "2Gi", 4 << 30),
    (2.0, "4Gi", 8 << 30),
];

pub(in crate::server::tenant_provisioning) fn started(journal: &Journal) -> bool {
    journal
        .steps
        .iter()
        .any(|step| step.action.operation == BOOTSTRAP)
}

pub(in crate::server::tenant_provisioning) fn transfer_started(journal: &Journal) -> bool {
    journal
        .steps
        .get(2)
        .is_some_and(|s| s.action.operation == TRANSFER)
}

fn measurement_failed(error: String) -> ApiError {
    // Keep the recovery handle for an unreleased pin, not local I/O paths.
    let message = match error.split_once(": ") {
        Some(("maintenance_pin_release_failed", _)) => error,
        Some((code, _))
            if !code.is_empty()
                && code
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
        {
            format!("encrypted image measurement failed: {code}")
        }
        _ => "encrypted image measurement failed".into(),
    };
    ApiError::new(
        StatusCode::CONFLICT,
        "seed_successor_measurement_failed",
        message,
    )
}

fn mismatch() -> ApiError {
    conflict(
        "seed_bootstrap_mismatch",
        "the first writer requires the original reserved create, seed, validator and archive policy",
    )
}

pub(in crate::server::tenant_provisioning) fn check_fence(
    journal: &Journal,
    action: &Action,
    epoch: Option<u64>,
    observed: Option<&str>,
) -> Result<(), ApiError> {
    if matches!(action.operation.as_str(), BOOTSTRAP | TRANSFER)
        && (journal.closed
            || journal.bootstrap_excluded
            || epoch.is_none()
            || journal.attempt.as_deref() != Some(admin::SEED_ATTEMPT)
            || observed.is_some_and(|value| !is_hex(value, 64))
            || action.resource != action.operation
            || action.destructive != (action.operation == TRANSFER))
    {
        return Err(mismatch());
    }
    Ok(())
}

pub(in crate::server::tenant_provisioning) fn check_action(
    journal: &Journal,
    action: &Action,
) -> Result<(), ApiError> {
    if !matches!(action.operation.as_str(), BOOTSTRAP | TRANSFER) {
        return if started(journal) {
            Err(install::unauthorized())
        } else {
            Ok(())
        };
    }
    let seed = recorded_seed(journal).ok_or_else(mismatch)?;
    let first = &journal.steps[0];
    if seed.lineage == 0
        || !is_hex(&seed.digest, 64)
        || first.sequence != 1
        || first.attempt != admin::SEED_ATTEMPT
        || first.arm_operation.is_some()
        || first.action != seed_action(&seed.digest)
        || !matches!(&first.outcome, StepOutcome::Settled { observed } if observed == &seed_observed(&seed))
    {
        return Err(mismatch());
    }
    match (action.operation.as_str(), journal.steps.as_slice()) {
        (BOOTSTRAP, [_]) => Ok(()),
        (TRANSFER, [_, step])
            if step.sequence == 2
                && step.attempt == admin::SEED_ATTEMPT
                && step.arm_operation.is_none()
                && step.action.operation == BOOTSTRAP
                && step.action.resource == BOOTSTRAP
                && !step.action.destructive
                && matches!(&step.outcome, StepOutcome::Settled { observed } if is_hex(observed, 64)) =>
        {
            Ok(())
        }
        _ => Err(mismatch()),
    }
}

pub(in crate::server::tenant_provisioning) struct LocalPending {
    pub publication: DecisionFile,
    pub transfer: DecisionFile,
    pub configuration: DecisionFile,
    pub decision: DecisionFile,
    pub review: Value,
    pub approval_sha256: String,
    pub approval_version: String,
}

impl LocalPending {
    fn confirm(&self, directory: &Directory, op: &str) -> Result<(), ApiError> {
        self.publication.confirm(directory, op)?;
        self.transfer.confirm(directory, op)?;
        self.configuration.confirm(directory, op)?;
        self.decision.confirm(directory, op)
    }
}

pub(in crate::server::tenant_provisioning) struct LocalCapacity {
    pub configuration: PairedConfiguration,
    pub capacity: DecisionFile,
    pub approval_sha256: String,
    pub approval_version: String,
    pub review_files: Option<[DecisionFile; 3]>,
}

/// Explicit opt-in to the offline handoff, not approval to run the
/// retained installer's Azure Files launch as a disposable writer.
pub(in crate::server::tenant_provisioning) struct Request<'a> {
    pub intent: &'a Intent,
    pub generation: u64,
    pub validator: &'a str,
    pub policy: &'a Admitted,
    pub local_publication: Option<&'a DecisionFile>,
    pub local_pending: Option<&'a LocalPending>,
    pub local_capacity: Option<&'a LocalCapacity>,
}

pub(in crate::server::tenant_provisioning) enum Platform<'a> {
    Preflight(&'a aca::preflight_evidence::Source),
    Pending {
        prepared: worker::Prepared<'a>,
        review_version: &'a str,
        work_dir: &'a Path,
    },
    #[cfg(all(test, target_os = "linux"))]
    Delivery(Admission<'a>),
}

#[cfg(all(test, target_os = "linux"))]
impl<'a> From<Admission<'a>> for Platform<'a> {
    fn from(admission: Admission<'a>) -> Self {
        Self::Delivery(admission)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct ReviewedWriter {
    acknowledgement: TransferAcknowledgement,
    record: String,
    measurement_line: String,
    deployment_approval_sha256: String,
}

impl ReviewedWriter {
    pub(in crate::server::tenant_provisioning) fn pending(
        ops: &Operations,
        intent: &Intent,
        step: &BootstrapStep,
    ) -> Result<Option<(Self, String)>, ApiError> {
        let BootstrapStep::ApproveDeployment {
            acknowledgement,
            record,
            measurement_line,
            approval,
        } = step
        else {
            return Err(mismatch());
        };
        let Some((bytes, version)) =
            ops.get(&ops.name(&intent.operation_id, deployment::REVIEW))?
        else {
            return Ok(None);
        };
        if version.trim().is_empty() || bytes != approval.bytes(intent)? {
            return Err(deployment::changed());
        }
        Ok(Some((
            Self {
                acknowledgement: acknowledgement.clone(),
                record: record.clone(),
                measurement_line: measurement_line.clone(),
                deployment_approval_sha256: sha256_hex(&bytes),
            },
            version,
        )))
    }
}

pub(in crate::server::tenant_provisioning) struct PairedConfiguration {
    pub(in crate::server::tenant_provisioning) transfer: LocalTransfer,
    pub(in crate::server::tenant_provisioning) file: DecisionFile,
    pub(in crate::server::tenant_provisioning) review: Value,
    pub(in crate::server::tenant_provisioning) controller_pending: bool,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) enum BootstrapStep {
    Publish {},
    /// The controller may only archive a Create with pre-existing paired trust.
    #[serde(skip)]
    PublishPaired,
    #[serde(skip)]
    ReviewPaired,
    #[serde(skip)]
    TransferPaired(LocalTransfer),
    #[serde(skip)]
    ReviewWriterPaired(LocalTransfer),
    #[serde(skip)]
    ApproveWriterPaired(PairedConfiguration),
    #[serde(skip)]
    ReviewSizingPaired {
        decision: PairedConfiguration,
        compute: bool,
    },
    Transfer {
        acknowledgement: TransferAcknowledgement,
    },
    WriterPlan {
        acknowledgement: TransferAcknowledgement,
    },
    ApproveWriter {
        acknowledgement: TransferAcknowledgement,
        approval: WriterApproval,
        #[serde(default)]
        controller_pending: bool,
    },
    ApproveDeployment {
        acknowledgement: TransferAcknowledgement,
        record: String,
        measurement_line: String,
        approval: Box<deployment::Approval>,
    },
    PreflightWriter(ReviewedWriter),
    DeliverWriter(ReviewedWriter),
    /// Read-only sizing of the recorded writer configuration approval.
    CapacityRequirements {
        acknowledgement: TransferAcknowledgement,
    },
    MeasureImage {
        acknowledgement: TransferAcknowledgement,
        work_dir: PathBuf,
        scratch_bytes: u64,
    },
    MeasureCapacity {
        acknowledgement: TransferAcknowledgement,
        work_dir: PathBuf,
        scratch_bytes: u64,
        approval_sha256: String,
        binary_sha256: String,
        record: String,
        record_sha256: String,
    },
    PublishPending {
        acknowledgement: TransferAcknowledgement,
    },
    #[serde(skip)]
    InitializePending {
        acknowledgement: TransferAcknowledgement,
        approval_sha256: String,
    },
    RenewPending {
        acknowledgement: TransferAcknowledgement,
    },
    ProbeWriter {
        acknowledgement: TransferAcknowledgement,
    },
    ReaderPlan {
        acknowledgement: TransferAcknowledgement,
        reader: reader_inputs::FirstReader,
        // A preview remains available after withdrawal. Approval does not.
        #[serde(skip)]
        require_pending: bool,
    },
}

/// Configuration review only. This is neither a capacity qualification
/// nor evidence that a credential-bearing request was sent to ARM.
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct WriterApproval {
    app_resource_id: String,
    config_digest: String,
    receipt: String,
    binding_sha256: String,
}

impl WriterApproval {
    /// The exact record an approval of this create keeps.
    fn bytes(&self, intent: &Intent, controller_pending: bool) -> Result<Vec<u8>, ApiError> {
        let mut record = json!({
            "schema":"vlite.seed-successor-approval/1",
            "operation_id":intent.operation_id, "request_digest":intent.request_digest,
            "tenant_id":intent.tenant_id, "approval":self
        });
        if controller_pending {
            record["schema"] = json!("vlite.seed-successor-approval/2");
            record["controller_pending"] = json!(true);
        }
        serde_json::to_vec(&record).map_err(internal)
    }

    // The original create-only approval selects the sole initializer. Older
    // approvals may already have had a witness which was later deleted.
    fn controller_pending(&self, intent: &Intent, bytes: &[u8]) -> Result<bool, ApiError> {
        if bytes == self.bytes(intent, false)? {
            Ok(false)
        } else if bytes == self.bytes(intent, true)? {
            Ok(true)
        } else {
            Err(approval_mismatch())
        }
    }

    fn record(
        &self,
        ops: &Operations,
        intent: &Intent,
        controller_pending: bool,
    ) -> Result<(), ApiError> {
        let name = ops.name(&intent.operation_id, APPROVAL);
        let bytes = self.bytes(intent, controller_pending)?;
        ops.create(&name, &bytes)?;
        if ops.get(&name)?.ok_or_else(indeterminate)?.0 != bytes {
            return Err(conflict(
                "successor_approval_conflict",
                "a different writer configuration approval is already recorded for this create",
            ));
        }
        Ok(())
    }
}

fn initialization_spent() -> ApiError {
    conflict(
        "pending_initialization_spent",
        "the initial pending admission cannot be retried; inspect the existing witness",
    )
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) enum Outcome {
    Published(Box<LossReport>),
    Transferred(Transferred),
    Plan(Value),
    ConfigurationApproved,
}

impl From<&LossReport> for TransferAcknowledgement {
    fn from(report: &LossReport) -> Self {
        Self {
            report_id: report.report_id.clone(),
            expected_epoch: report.epoch.into(),
            expected_revision: report.revision.clone(),
        }
    }
}

fn digest(value: &impl Serialize) -> Result<String, ApiError> {
    Ok(sha256_hex(&serde_json::to_vec(value).map_err(internal)?))
}

fn approval_mismatch() -> ApiError {
    conflict(
        "successor_approval_mismatch",
        "the recorded configuration must match the writer reviewed before this claim",
    )
}

/// Inspect only the attempt that won the verified claim. This checks
/// consistency at claim time, not qualification or current free space.
fn claimed_capacity(
    sets: &Sets,
    claim: &image::Receipt,
    authority_claim_ms: Option<u64>,
    restore: &RestorePlan,
    growth: u64,
    allowance: u64,
) -> Result<(CapacityFile, Option<String>), ApiError> {
    let unproven = || {
        conflict(
            "seed_successor_capacity_unproven",
            "the writer's linked attempt, capacity file and claim-time sample must agree",
        )
    };
    let attempt = &claim.attempt;
    let (store, prefix) = sets.coordination();
    let members = Membership::open(&*store, &prefix, attempt.epoch).map_err(|_| unproven())?;
    let (member, request) = members.lookup(&attempt.nonce).map_err(|_| unproven())?;
    let request = request.ok_or_else(unproven)?;
    let context = &member.context;
    if context.writer_profile != "disposable-v1"
        || context.incarnation != attempt.installation_id
        || context.scope != attempt.scope_id
        || context.lineage != attempt.lineage
        || context.store_prefix != prefix
        || member.expected.revision != attempt.revision
        || member.expected.etag != attempt.etag
        || member.expected.base != attempt.base
    {
        return Err(unproven());
    }
    let (record, file) = members
        .capacity_with_file(&member)
        .map_err(|_| unproven())?
        .ok_or_else(unproven)?;
    let claimed = authority_claim_ms.ok_or_else(unproven)?;
    if file.platform.binary_sha256 != member.binary_sha256
        || member.registered_unix_ms == 0
        || member.registered_unix_ms > record.sampled_unix_ms
        || record.sampled_unix_ms > request.requested_unix_ms
        || request.requested_unix_ms > claimed
        || claimed > claim.claimed_unix_ms
        || claim.claimed_unix_ms > unix_ms()
    {
        return Err(unproven());
    }
    // The sample follows release of the restore reservation. Check that
    // the original peak could fit, but don't charge it to this sample again.
    let peak = file.restore_peak(restore).map_err(|_| unproven())?;
    if file
        .budget_bytes
        .checked_add(file.free_reserve_bytes)
        .is_none_or(|required| required > allowance)
        || peak
            .additional_bytes
            .checked_add(file.overhead_bytes)
            .is_none_or(|required| required > file.budget_bytes)
    {
        return Err(unproven());
    }
    // confirmed_seed accepts a snapshot only, so its authenticated length
    // is exactly the restored length checked by the writer before claim.
    if restore.segments != 0 {
        return Err(unproven());
    }
    ClaimedAttempt::replacement_fit(&file, restore.database, growth).map_err(|_| unproven())?;
    ClaimedAttempt::admit_startup(&record.sample, restore.database, growth)
        .map_err(|_| unproven())?;
    Ok((file, member.replica))
}

fn consumption_tier(body: &Value) -> Option<u64> {
    if aca::at(body, &["properties", "workloadProfileName"])
        .ok()?
        .is_some()
    {
        return None;
    }
    let containers = aca::at(body, &["properties", "template", "containers"])
        .ok()??
        .as_array()?;
    let [main] = containers.as_slice() else {
        return None;
    };
    let resources = aca::at(main, &["resources"]).ok()??;
    if resources.as_object()?.len() != 2 {
        return None;
    }
    let (cpu, memory) = (&resources["cpu"], &resources["memory"]);
    CONSUMPTION
        .into_iter()
        .find(|(vcpu, size, _)| cpu.as_f64() == Some(*vcpu) && memory == *size)
        .map(|(_, _, bytes)| bytes)
}

fn reader_allowance(body: &Value) -> Result<u64, ApiError> {
    let unsupported = || {
        conflict(
            "reader_capacity_unsupported",
            "the reader needs a supported single-container Consumption size and its replica-local data volume",
        )
    };
    if aca::at(body, &["properties", "template", "initContainers"])?
        .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        || aca::reader_delivery(body)?.is_none()
    {
        return Err(unsupported());
    }
    consumption_tier(body).ok_or_else(unsupported)
}

pub(super) fn consumption_allowance(body: &Value) -> Result<u64, ApiError> {
    let template = &body["properties"]["template"];
    let main = &template["containers"][0];
    let only_data = aca::at(template, &["volumes"])
        .ok()
        .flatten()
        .and_then(Value::as_array)
        .and_then(|volumes| volumes.split_first())
        .is_some_and(|(data, rest)| {
            *data == json!({"name":"data","storageType":"EmptyDir"})
                && rest.iter().all(|volume| volume["storageType"] == "Secret")
        });
    let (Some(allowance), Some(_), Ok(None), true) = (
        consumption_tier(body),
        main["image"].as_str(),
        aca::at(template, &["initContainers"]),
        only_data,
    ) else {
        return Err(conflict(
            "seed_successor_capacity_unsupported",
            "only a single-container writer of 0.25/0.5Gi, 0.5/1Gi, 1/2Gi or 2/4Gi on the Consumption profile whose only non-secret volume is its EmptyDir data volume can be sized",
        ));
    };
    Ok(allowance)
}

/// Compare independent phase floors, not cumulative reservations, with the
/// replica allowance. This is not a measurement or a qualification.
pub(in crate::server::tenant_provisioning) fn capacity(
    body: &Value,
    restore: &RestorePlan,
    growth: u64,
    scratch_bytes: Option<u64>,
) -> Result<Value, ApiError> {
    let allowance = consumption_allowance(body)?;
    let main = &body["properties"]["template"]["containers"][0];
    // needed() saturates on overflow, above every supported allowance.
    let floor = restore.needed();
    let Some(restored) = restore
        .database
        .checked_add(restore.segments)
        .filter(|_| floor <= allowance)
    else {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "seed_successor_capacity_insufficient",
            format!(
                "restoring the transferred head needs {floor} bytes; the writer's Consumption replica allows {allowance}"
            ),
        ));
    };
    let insufficient = || {
        conflict(
            "seed_successor_capacity_insufficient",
            "the encrypted baseline, first write or subsequent restart exceeds the writer's storage or snapshot limit",
        )
    };
    let [baseline, write] =
        ClaimedAttempt::startup_peaks(restored, growth).map_err(|_| insufficient())?;
    let download = ClaimedAttempt::planned_peak(restored, growth).map_err(|_| insufficient())?;
    let claim = ClaimedAttempt::claim_peak(restored, growth).map_err(|_| insufficient())?;
    let baseline_floor = restored
        .checked_add(baseline.additional_bytes)
        .ok_or_else(insufficient)?;
    let write_floor = restored
        .checked_add(write.additional_bytes)
        .ok_or_else(insufficient)?;
    let writer_floor = floor.max(baseline_floor).max(write_floor);
    let minimum_budget =
        ClaimedAttempt::minimum_replacement_budget(restore, growth).map_err(|_| insufficient())?;
    if minimum_budget > allowance || download.additional_bytes > allowance {
        return Err(insufficient());
    }
    if let Some(budget) = scratch_bytes
        && (budget > allowance
            || restore
                .exercise_bytes()
                .is_none_or(|required| required > budget))
    {
        return Err(conflict(
            "seed_successor_capacity_insufficient",
            "scratch_bytes must cover the restore and the extra spool without exceeding the writer's Consumption allowance",
        ));
    }
    Ok(json!({
        "writer":{
            "image":main["image"], "cpu":main["resources"]["cpu"],
            "memory":main["resources"]["memory"], "workload_profile":"Consumption",
            "volume":"data", "storage_type":"EmptyDir", "emptydir_allowance_bytes":allowance
        },
        "restore":{
            "database_bytes":restore.database, "bundle_bytes":restore.bundle,
            "segment_bytes":restore.segments, "restored_bytes":restored,
            "margin_bytes":RESTORE_SPACE_MARGIN, "floor_bytes":floor
        },
        "first_publication":{
            "additional_bytes":baseline.additional_bytes, "additional_inodes":baseline.inodes,
            "floor_bytes":baseline_floor
        },
        "first_write":{
            "growth_bytes":growth, "retained_spool_bytes":restored,
            "additional_bytes":write.additional_bytes, "additional_inodes":write.inodes,
            "floor_bytes":write_floor
        },
        "before_download":{"additional_bytes":download.additional_bytes, "additional_inodes":download.inodes},
        "before_claim":{"additional_bytes":claim.additional_bytes, "additional_inodes":claim.inodes},
        "writer_floor_bytes":writer_floor,
        "minimum_budget_bytes":minimum_budget,
        "headroom_bytes":allowance - floor
    }))
}

impl Request<'_> {
    fn pending(&self, seed: &SeedReceipt) -> projection::Pending {
        projection::Pending {
            operation_id: self.intent.operation_id.clone(),
            audience: runtime::audience(&self.intent.tenant_id),
            lineage: seed.lineage,
            validator: self.validator.to_owned(),
        }
    }

    fn confirm_pending(&self, d: &Deployments) -> Result<(), ApiError> {
        if let Some(local) = self.local_pending {
            local.confirm(&d.custody()?, &self.intent.operation_id)?;
        }
        Ok(())
    }

    fn check_slot(
        &self,
        ops: &Operations,
        state: &Snapshot,
        seed: &SeedReceipt,
    ) -> Result<credentials::Grant, ApiError> {
        let intent = self.intent;
        if !admin::reserved_create(state, intent)
            || state
                .lifecycle(&intent.tenant_id)
                .map(|slot| slot.generation)
                != Some(self.generation)
            || ops.delivered(&intent.operation_id)?.credential_id != self.validator
        {
            return Err(mismatch());
        }
        let grant = validator_bound(ops, state, intent, self.validator, seed.lineage, unix_ms())?;
        delivery::check_installer_grant(state, intent, &grant)?;
        Ok(grant)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::server::tenant_provisioning) fn run_over(
        &self,
        d: &Deployments,
        ack: Option<&TransferAcknowledgement>,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<Outcome, ApiError> {
        let step = match ack {
            Some(ack) => BootstrapStep::Transfer {
                acknowledgement: ack.clone(),
            },
            None => BootstrapStep::Publish {},
        };
        self.execute(
            d,
            &step,
            None,
            connect,
            || panic!("unexpected ARM probe"),
            None,
        )
    }

    pub(in crate::server::tenant_provisioning) fn execute<'a>(
        &self,
        d: &Deployments,
        step: &BootstrapStep,
        expected_app: Option<&str>,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
        open_probe: impl FnOnce() -> Result<Probe<'a>, ApiError>,
        platform: Option<Platform<'_>>,
    ) -> Result<Outcome, ApiError> {
        let ack = match step {
            BootstrapStep::Publish {}
            | BootstrapStep::PublishPaired
            | BootstrapStep::ReviewPaired => None,
            BootstrapStep::TransferPaired(approval)
            | BootstrapStep::ReviewWriterPaired(approval) => Some(&approval.acknowledgement),
            BootstrapStep::ApproveWriterPaired(decision)
            | BootstrapStep::ReviewSizingPaired { decision, .. } => {
                Some(&decision.transfer.acknowledgement)
            }
            BootstrapStep::Transfer { acknowledgement }
            | BootstrapStep::WriterPlan { acknowledgement }
            | BootstrapStep::PublishPending { acknowledgement }
            | BootstrapStep::InitializePending {
                acknowledgement, ..
            }
            | BootstrapStep::RenewPending { acknowledgement }
            | BootstrapStep::ProbeWriter { acknowledgement }
            | BootstrapStep::CapacityRequirements { acknowledgement }
            | BootstrapStep::MeasureCapacity {
                acknowledgement, ..
            }
            | BootstrapStep::MeasureImage {
                acknowledgement, ..
            }
            | BootstrapStep::ApproveWriter {
                acknowledgement, ..
            }
            | BootstrapStep::ApproveDeployment {
                acknowledgement, ..
            }
            | BootstrapStep::ReaderPlan {
                acknowledgement, ..
            } => Some(acknowledgement),
            BootstrapStep::PreflightWriter(input) | BootstrapStep::DeliverWriter(input) => {
                Some(&input.acknowledgement)
            }
        };
        let intent = self.intent;
        let op = &intent.operation_id;
        let tenant = &intent.tenant_id;
        let Payload::Create {
            archive_target: Some(archive),
            ..
        } = &intent.payload
        else {
            return Err(mismatch());
        };
        let deployment = archive.deployment_id.as_deref().ok_or_else(mismatch)?;
        let lock = d.seed_lock(op)?;
        // A readiness probe holds this lock across ARM and HTTPS reads.
        // The serial Pending worker must still reach the other tenants.
        let _guard = match step {
            BootstrapStep::InitializePending { .. } | BootstrapStep::RenewPending { .. } => {
                lock.try_lock().map_err(|error| match error {
                    std::sync::TryLockError::WouldBlock => ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "pending_writer_busy",
                        "the writer operation is busy; retry with the current approval",
                    ),
                    std::sync::TryLockError::Poisoned(error) => internal(error),
                })?
            }
            _ => lock.lock().map_err(internal)?,
        };
        let ops = d.ops();
        let (loaded, profile, _) = archive_target::linked_writer(ops, deployment)?;
        if loaded.intent != *intent {
            return Err(mismatch());
        }
        profile.require_bound_creates(op)?;
        let body = profile.installer_body(op).ok_or_else(mismatch)?;
        let bound = delivery::bound_installer(ops, &loaded, &profile, body)?;
        let policy = &self.policy.policy;
        let growth = policy
            .disposable_writer
            .ok_or_else(mismatch)?
            .max_unarchived_bytes;
        if policy.target != bound.archive || policy.validate().is_err() {
            return Err(mismatch());
        }
        let envs = delivery::environments(body);
        let [environment] = envs.as_slice() else {
            return Err(mismatch());
        };
        let fence = admin::seed_fence(ops, op)?;
        let handoff = published(ops, d.handoff()?, op)?;
        if expected_app.is_some_and(|id| id != handoff.destination.writer) {
            return Err(conflict(
                "writer_unbound",
                "the writer app is not the original reserved successor",
            ));
        }
        let seed = &handoff.receipt;
        let custody = d.custody()?;
        let launching = matches!(platform, Some(Platform::Pending { .. }));
        if launching
            && (!matches!(step, BootstrapStep::DeliverWriter(_))
                || self.local_pending.is_none()
                || self.local_capacity.is_none())
        {
            return Err(mismatch());
        }
        if self.local_pending.is_some()
            && !launching
            && !matches!(
                step,
                BootstrapStep::InitializePending { .. }
                    | BootstrapStep::RenewPending { .. }
                    | BootstrapStep::ReaderPlan { .. }
                    | BootstrapStep::ProbeWriter { .. }
            )
        {
            return Err(mismatch());
        }
        if let Some(local) = self.local_capacity
            && (!matches!(
                (step, &local.review_files, launching),
                (BootstrapStep::MeasureCapacity { .. }, None, false)
                    | (BootstrapStep::ApproveDeployment { .. }, Some(_), false)
                    | (BootstrapStep::DeliverWriter(_), Some(_), true)
            ) || ack != Some(&local.configuration.transfer.acknowledgement))
        {
            return Err(mismatch());
        }
        let paired = self.local_pending.is_some()
            || self.local_capacity.is_some()
            || matches!(
                step,
                BootstrapStep::PublishPaired
                    | BootstrapStep::ReviewPaired
                    | BootstrapStep::TransferPaired(_)
                    | BootstrapStep::ReviewWriterPaired(_)
                    | BootstrapStep::ApproveWriterPaired(_)
                    | BootstrapStep::ReviewSizingPaired { .. }
            );
        let check = || {
            let (current, state) = candidate_seed(ops, d.objects(), intent)?;
            self.check_slot(ops, &state, seed)?;
            if current != seed.seed()
                || delivery::recorded(ops, op)?
                || !install::seeded(&ops.journal(op)?, &handoff, &fence)
                || published(ops, d.handoff()?, op)? != handoff
            {
                return Err(mismatch());
            }
            storage::verify(ops, &profile, intent)?;
            ops.holds(op, &fence)?;
            if paired {
                custody.recorded_files(ops, &bound)?;
            }
            let original = custody.original(ops, &loaded, &profile, None)?;
            if let Some(file) = self.local_publication {
                file.confirm(&d.custody()?, op)?;
            }
            Ok(original)
        };
        let confirm_decisions = || {
            self.confirm_pending(d)?;
            if let Some(local) = self.local_capacity {
                // Only delivery can observe its own already-consumed intent.
                // Successor::deliver verifies its exact bytes and ETag on that path.
                if (!launching
                    && ops
                        .get(&ops.name(op, delivery::SUCCESSOR_INTENT))?
                        .is_some())
                    || (local.review_files.is_none()
                        && ops.get(&ops.name(op, deployment::REVIEW))?.is_some())
                {
                    return Err(deployment::changed());
                }
                self.local_publication
                    .ok_or_else(mismatch)?
                    .confirm(&custody, op)?;
                local.configuration.transfer.confirm(&custody, intent)?;
                local.configuration.file.confirm(&custody, op)?;
                local.capacity.confirm(&custody, op)?;
                if let Some(files) = &local.review_files {
                    for file in files {
                        file.confirm(&custody, op)?;
                    }
                }
            }
            match step {
                BootstrapStep::TransferPaired(approval)
                | BootstrapStep::ReviewWriterPaired(approval) => {
                    if let Some(file) = self.local_publication {
                        file.confirm(&custody, op)?;
                    }
                    approval.confirm(&custody, intent)?;
                }
                BootstrapStep::ApproveWriterPaired(decision)
                | BootstrapStep::ReviewSizingPaired { decision, .. } => {
                    self.local_publication
                        .ok_or_else(mismatch)?
                        .confirm(&custody, op)?;
                    decision.transfer.confirm(&custody, intent)?;
                    decision.file.confirm(&custody, op)?;
                }
                _ => {}
            }
            Ok::<_, ApiError>(())
        };
        let original = check()?;
        confirm_decisions()?;
        let name = ops.name(op, APPROVAL);
        let read_approval = || {
            let approval = ops.get(&name)?.ok_or_else(|| {
                conflict(
                    "successor_approval_missing",
                    "the writer configuration approval recorded before claim is required",
                )
            })?;
            if approval.1.trim().is_empty() {
                return Err(approval_mismatch());
            }
            Ok(approval)
        };
        // Bracket even the first archive read with the approval version for a live review.
        let live_sizing = matches!(step, BootstrapStep::ReviewSizingPaired { .. });
        let live_review = live_sizing || self.local_capacity.is_some();
        let live_approval = live_review.then(read_approval).transpose()?;
        if let Some(local) = self.local_capacity {
            let (bytes, version) = live_approval.as_ref().ok_or_else(approval_mismatch)?;
            if local.approval_version != *version || local.approval_sha256 != sha256_hex(bytes) {
                return Err(approval_mismatch());
            }
        }
        let sets = connect(&bound.archive)?;
        let (store, prefix) = sets.coordination();
        if prefix != bound.archive.prefix {
            return Err(mismatch());
        }
        let authority = AuthorityStore::new(store.clone(), prefix.clone());
        let guards = Guards::of(&authority);
        let input = Publish {
            authority: &authority,
            sets: &sets,
            guards: &guards,
            policy: &self.policy.capture()?,
            installation: &install::installation_id(intent),
            scope: tenant,
            staging: &custody.path.join("tenant-seeds"),
            seed_id: op,
            config: &SeedConfig::from_loaded(&loaded)?,
        };
        let seed_digest = bootstrap::seed_digest(&input, seed)?;
        let target = TargetBinding {
            target_id: deployment.to_owned(),
            app_resource_id: handoff.destination.writer.clone(),
            environment_resource_id: (*environment).to_owned(),
            installation_id: input.installation.to_owned(),
            scope_id: tenant.clone(),
            lineage: cloud_backup::lineage_hex(seed.lineage),
            authority_store_id: lifecycle::store_id(&bound.archive).map_err(|_| mismatch())?,
            authority_prefix: prefix,
            route_receipt_digest: d9_readers::wp_b1::not_activated_route_receipt_digest(
                &seed_digest,
            ),
            lifecycle_generation: self.generation.into(),
        };
        if !target.valid() {
            return Err(mismatch());
        }
        let action = Action {
            resource: BOOTSTRAP.into(),
            operation: BOOTSTRAP.into(),
            request_digest: digest(&(
                "vlite.seed-bootstrap/1",
                &intent.request_digest,
                &target,
                input.policy,
                &handoff,
                self.validator,
                fence.epoch,
            ))?,
            destructive: false,
        };
        let (journal, journal_version) = ops.read_journal(op)?;
        let bootstrap = journal.steps.get(1);
        if bootstrap.is_some_and(|s| {
            s.action != action
                || s.sequence != 2
                || s.attempt != fence.attempt
                || s.arm_operation.is_some()
        }) {
            return Err(mismatch());
        }
        let marked =
            |state: &Snapshot| state.writer_profile(tenant) == Some(WriterProfile::DisposableV1);
        let phase = || {
            let (objects, root) = transfer::journal(ops);
            lifecycle::stage(objects, &root, &intent.principal, op, &target)
        };
        // The sealed T as current authority: its exact phase-two claim
        // still holds. `phase` is history, which answers after supersession.
        let landed = || {
            let (objects, root) = transfer::journal(ops);
            lifecycle::landed(objects, &root, &intent.principal, op, &target)
        };
        let bound_target = || {
            let binding = ops.binding(op)?.ok_or_else(mismatch)?;
            if binding.target != target
                || binding.guard_bound.is_some()
                || binding.request_digest != intent.request_digest
                || binding.tenant != *tenant
                || !marked(&d.objects().read()?.0)
            {
                return Err(mismatch());
            }
            Ok(binding)
        };
        let owner = || {
            let (id, version) =
                Sets::read_owner(&*store, authority.prefix())?.ok_or_else(mismatch)?;
            if id != input.installation || version.trim().is_empty() {
                return Err(mismatch());
            }
            Ok(version)
        };
        let Some(ack) = ack else {
            if journal.steps.len() > 2 || guards.current()?.is_some() || phase()? != Stage::Absent {
                return Err(mismatch());
            }
            // Inspection must never enter the journal, claim, repair or
            // settlement paths, even when an interrupted publish could resume.
            if matches!(step, BootstrapStep::ReviewPaired) {
                let Some(StepOutcome::Settled { observed }) = bootstrap.map(|s| &s.outcome) else {
                    return Err(mismatch());
                };
                check_fence(&journal, &action, Some(fence.epoch), Some(observed))?;
                let binding = bound_target()?;
                let version = owner()?;
                let before = authority.read()?;
                let (receipt, _) = bootstrap::confirmed_seed(&input, seed, &original)?;
                let report = seed_report(&before, &target, &receipt)?;
                let acknowledgement = TransferAcknowledgement::from(&report);
                if *observed != digest(&(&receipt, &version, &acknowledgement))? {
                    return Err(mismatch());
                }
                check()?;
                if bound_target()? != binding
                    || owner()? != version
                    || phase()? != Stage::Absent
                    || guards.current()?.is_some()
                    || authority.read()? != before
                    || ops.journal(op)? != journal
                {
                    return Err(mismatch());
                }
                return Ok(Outcome::Plan(json!({
                    "report": report.decimal_view(),
                    "acknowledgement": acknowledgement,
                })));
            }
            let existing = sets.read_authority()?;
            let binding = ops.binding(op)?;
            let profiled = marked(&d.objects().read()?.0);
            if bootstrap.is_none() && (binding.is_some() || profiled || existing.is_some())
                || existing.as_ref().is_some_and(|a| {
                    binding.is_none() || a.record.epoch != 1 || a.record.binding.is_some()
                })
            {
                return Err(mismatch());
            }
            if existing.is_none() {
                if profiled {
                    return Err(mismatch());
                }
                bootstrap::check_fresh(&input, seed, &original)?;
            }
            if paired {
                check()?;
            }
            let settled = matches!(
                ops.record_fenced(op, &fence, &action)?,
                Decision::Settled(2)
            );
            // Marking follows durable receipt publication. Even a lost
            // journal settlement cannot justify repairing either artifact.
            let (binding, receipt) = if settled || profiled {
                (
                    bound_target()?,
                    bootstrap::confirmed_seed(&input, seed, &original)?.0,
                )
            } else {
                check()?;
                let binding = match binding {
                    Some(held) => held,
                    None => ops.bind_target(d.objects(), &guards, tenant, op, &target)?,
                };
                if binding.guard_bound.is_some()
                    || binding.request_digest != intent.request_digest
                    || binding.tenant != *tenant
                    || binding.target != target
                {
                    return Err(mismatch());
                }
                if let Some(file) = self.local_publication {
                    file.confirm(&d.custody()?, op)?;
                }
                (
                    binding,
                    bootstrap::publish_encrypted(&input, seed, &original)?,
                )
            };
            let observed = authority.read()?;
            let report = seed_report(&observed, &target, &receipt)?;
            let version = owner()?;
            let confirm = || {
                check()?;
                if ops.binding(op)?.as_ref() != Some(&binding)
                    || owner()? != version
                    || guards.current()?.is_some()
                    || authority.read()? != observed
                {
                    return Err(mismatch());
                }
                Ok(())
            };
            if !settled && !profiled {
                lifecycle_cas_guarded(
                    d.objects(),
                    unix_ms(),
                    marked,
                    |state| {
                        self.check_slot(ops, state, seed)?;
                        state.mark_writer_profile(tenant, op, WriterProfile::DisposableV1)
                    },
                    confirm,
                )?;
            }
            confirm()?;
            bound_target()?;
            let expected = TransferAcknowledgement::from(&report);
            let witness = digest(&(&receipt, &version, &expected))?;
            ops.settle_fenced(op, &fence, 2, &witness)?;
            return Ok(Outcome::Published(Box::new(report)));
        };

        // Acknowledgement is a distinct request. A retry after T uses
        // only the recorded publication; it must never claim the seed again.
        let Some(StepOutcome::Settled { observed }) = bootstrap.map(|s| &s.outcome) else {
            return Err(mismatch());
        };
        let binding = bound_target()?;
        // A capacity trial must not stream the seed just to find out that
        // it cannot fit. Only this observational step defers payload checks.
        let read_seed = || {
            if matches!(step, BootstrapStep::MeasureCapacity { .. }) {
                bootstrap::stored_publication(&input, seed).map(|receipt| (receipt, None))
            } else {
                bootstrap::confirmed_seed(&input, seed, &original)
                    .map(|(receipt, header)| (receipt, Some(header)))
            }
        };
        let (receipt, header) = read_seed()?;
        let version = owner()?;
        if *observed != digest(&(&receipt, &version, ack))? {
            return Err(mismatch());
        }
        let transfer = Action {
            resource: TRANSFER.into(),
            operation: TRANSFER.into(),
            request_digest: digest(&(
                "vlite.seed-bootstrap-transfer/1",
                &action.request_digest,
                observed,
                ack,
            ))?,
            destructive: true,
        };
        let prior = phase()?;
        if prior != Stage::Absent && guards.current()?.is_none() {
            return Err(mismatch());
        }
        let before = authority.read()?;
        if !prior.dispatched() {
            let report = seed_report(&before, &target, &receipt)?;
            if TransferAcknowledgement::from(&report) != *ack {
                return Err(mismatch());
            }
        }
        match journal.steps.as_slice() {
            [_, _] if prior == Stage::Absent && guards.current()?.is_none() => {}
            [_, _, step]
                if step.action == transfer
                    && step.sequence == 3
                    && step.attempt == fence.attempt
                    && step.arm_operation.is_none() =>
            {
                if let StepOutcome::Settled { observed } = &step.outcome
                    && !matches!(&prior, Stage::Landed { receipt, .. } if receipt == observed)
                {
                    return Err(mismatch());
                }
            }
            _ => return Err(mismatch()),
        }
        let confirm = || {
            if check()?.writer_binding() != original.writer_binding()
                || bound_target()? != binding
                || owner()? != version
            {
                return Err(mismatch());
            }
            confirm_decisions()
        };
        confirm()?;
        // Only transfer requests may record or dispatch T. A review uses
        // the same acknowledgement strictly to verify an existing seal.
        let planning = !matches!(
            step,
            BootstrapStep::Transfer { .. } | BootstrapStep::TransferPaired(_)
        );
        if planning
            && (journal.closed
                || journal.bootstrap_excluded
                || !matches!(
                    journal.steps.get(2).map(|s| &s.outcome),
                    Some(StepOutcome::Settled { .. })
                ))
        {
            return Err(mismatch());
        }
        let done = if planning
            || matches!(
                ops.record_fenced(op, &fence, &transfer)?,
                Decision::Settled(3)
            ) {
            let Stage::Landed { epoch, receipt, .. } = landed()? else {
                return Err(mismatch());
            };
            Transferred {
                phase_two_id: lifecycle::phase_two_id(&intent.principal, op, &target)?,
                epoch,
                receipt,
                fence: fence.clone(),
            }
        } else {
            if matches!(step, BootstrapStep::TransferPaired(_)) {
                // The journal CAS can block after the operator file was checked.
                confirm()?;
            }
            lifecycle::transfer(TransferRun {
                slots: d.slots(),
                operations: ops.clone(),
                journal: transfer::journal(ops),
                authority: store.clone(),
                store_id: target.authority_store_id.clone(),
                tenant: tenant.clone(),
                operation_id: op.clone(),
                principal: intent.principal.clone(),
                attempt: fence.attempt.clone(),
                target: target.clone(),
                acknowledgement: ack.clone(),
            })?
        };
        let Stage::Landed {
            epoch: 2,
            headless: false,
            receipt: sealed,
            record,
        } = landed()?
        else {
            return Err(mismatch());
        };
        if read_seed()?.0 != receipt {
            return Err(mismatch());
        }
        confirm()?;
        guards.check_owner_after_transfer(
            ops,
            &guard::OwnerTransfer {
                tenant,
                operation_id: op,
                fence: &fence,
                target: authority.prefix(),
            },
        )?;
        if done.epoch != 2
            || done.fence != fence
            || done.receipt != sealed
            || record.base.as_ref() != Some(&receipt.head)
            || record.writer_id.is_some()
            || record.head.is_some()
            || record.writer_profile != Some(WriterProfile::DisposableV1)
            || !matches!(guards.current()?, Some(g) if g.state == guard::State::WriteEnabled && g.operation_id == *op && g.tenant == *tenant)
        {
            return Err(mismatch());
        }
        if planning {
            let live = &before.record;
            let guard = guards.version()?.ok_or_else(mismatch)?;
            if guard.0.state != guard::State::WriteEnabled
                || guard.0.operation_id != *op
                || guard.0.tenant != *tenant
                || guard.1.trim().is_empty()
                || before.etag.trim().is_empty()
            {
                return Err(mismatch());
            }
            let files = custody.recorded_files(ops, &bound)?;
            let live_renewal =
                self.local_pending.is_some() && matches!(step, BootstrapStep::RenewPending { .. });
            let writer_transition = || {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "pending_writer_transition",
                    "the writer claim or head is changing; recheck before renewing",
                )
            };
            let recheck = || {
                confirm()?;
                let (current, version) = ops.read_journal(op)?;
                if current != journal
                    || ((self.local_pending.is_some() || live_review)
                        && (version != journal_version
                            || version.as_deref().is_none_or(|v| v.trim().is_empty())))
                    || custody.recorded_files(ops, &bound)? != files
                    || !matches!(landed()?, Stage::Landed { receipt, record: current, .. } if receipt == sealed && current == record)
                    || guards.version()?.as_ref() != Some(&guard)
                {
                    return Err(mismatch());
                }
                if authority.read()? != before {
                    return Err(if live_renewal {
                        writer_transition()
                    } else {
                        mismatch()
                    });
                }
                Ok(())
            };
            let plan = runtime::successor::plan(intent, &profile, &bound, policy, &files)?;
            if plan["app_resource_id"] != target.app_resource_id
                || plan["projection_sha256"]["archive-policy.json"] != input.policy.sha256
            {
                return Err(mismatch());
            }
            let prepare = |capacity: &CapacityFile| {
                runtime::successor::materialize(&bound, policy, &files, &plan, capacity)
            };
            // Approval names the sealed Recovering record, not the mutable
            // Serving head. After claim only the verified attempt supplies its ETag.
            let review = |source_etag: &str| -> Result<WriterApproval, ApiError> {
                Ok(WriterApproval {
                    app_resource_id: target.app_resource_id.clone(),
                    config_digest: plan["config_digest"].as_str().ok_or_else(mismatch)?.into(),
                    receipt: sealed.clone(),
                    binding_sha256: digest(&(
                        "vlite.seed-successor-review/1",
                        op,
                        &target,
                        &transfer.request_digest,
                        &done.phase_two_id,
                        &sealed,
                        &guard,
                        source_etag,
                        record.as_ref(),
                        original.writer_binding(),
                        &plan["schema"],
                        &plan["body"],
                        &plan["projection_sha256"],
                    ))?,
                })
            };
            let held = match step {
                _ if live_review => live_approval,
                BootstrapStep::CapacityRequirements { .. }
                | BootstrapStep::ApproveDeployment { .. }
                | BootstrapStep::PreflightWriter(_)
                | BootstrapStep::DeliverWriter(_)
                | BootstrapStep::PublishPending { .. }
                | BootstrapStep::InitializePending { .. }
                | BootstrapStep::RenewPending { .. }
                | BootstrapStep::ProbeWriter { .. }
                | BootstrapStep::MeasureCapacity { .. }
                | BootstrapStep::MeasureImage { .. }
                | BootstrapStep::ReaderPlan { .. } => Some(read_approval()?),
                _ => None,
            };
            let initialization_bytes = |sha: &str, version: &str| {
                serde_json::to_vec(&json!({
                    "schema":"vlite.seed-successor-pending-initialization/1",
                    "operation_id":op, "tenant_id":tenant,
                    "approval_sha256":sha, "approval_version":version,
                    "validator":self.validator, "acknowledgement":ack,
                }))
                .map_err(internal)
            };
            let mut prior_initialization = None;
            if let Some(local) = self.local_pending {
                let (bytes, version) = held.as_ref().ok_or_else(approval_mismatch)?;
                if local.approval_sha256 != sha256_hex(bytes) || local.approval_version != *version
                {
                    return Err(approval_mismatch());
                }
                if !matches!(step, BootstrapStep::InitializePending { .. }) {
                    let spent = ops
                        .get(&ops.name(op, INITIALIZATION))?
                        .ok_or_else(initialization_spent)?;
                    if spent.1.trim().is_empty()
                        || spent.0 != initialization_bytes(&local.approval_sha256, version)?
                    {
                        return Err(initialization_spent());
                    }
                    prior_initialization = Some(spent);
                }
            }
            let check_approval = || {
                if held.is_some() && ops.get(&name)? != held {
                    return Err(approval_mismatch());
                }
                if prior_initialization.is_some()
                    && ops.get(&ops.name(op, INITIALIZATION))? != prior_initialization
                {
                    return Err(initialization_spent());
                }
                confirm_decisions()
            };
            let preview = |draft: &WriterApproval| {
                json!({
                    "epoch":done.epoch, "deployable":false,
                    "authority_revision":record.revision, "approval_draft":draft,
                    "projection_sha256":plan["projection_sha256"],
                })
            };
            let check_mode = |draft: &WriterApproval, bytes: &[u8]| {
                let controller = draft.controller_pending(intent, bytes)?;
                if self
                    .local_pending
                    .is_some_and(|local| !controller || local.review != preview(draft))
                {
                    return Err(approval_mismatch());
                }
                Ok(controller)
            };
            let seed_restore = || {
                let key = resolve_key(input.config, &original)?.ok_or_else(mismatch)?;
                let restore = sets.restore_plan_with_key(&receipt.head, Some(&key))?;
                Ok::<_, ApiError>((key, restore))
            };
            let publisher = || {
                let (objects, prefix) = connect(&bound.control)?.coordination();
                if prefix != bound.control.prefix {
                    return Err(mismatch());
                }
                projection::Publisher::new(
                    d.objects().clone(),
                    objects,
                    format!("{prefix}{}", runtime::CONTROL_OBJECT),
                    runtime::S_CTL_MS,
                )
                .map_err(|_| mismatch())
            };
            // The writer polls before it claims. Only the sealed, unclaimed
            // transfer may establish admission. A live claim can only renew it.
            let write_pending = |validate: &dyn Fn() -> Result<(), ApiError>| {
                let publisher = publisher()?;
                let pending = self.pending(seed);
                let check = |snapshot: &Snapshot| {
                    validate()?;
                    if !marked(snapshot) {
                        return Err(mismatch());
                    }
                    self.check_slot(ops, snapshot, seed).map(drop)
                };
                let (stage, written) = match step {
                    BootstrapStep::PublishPending { .. } => (
                        "pending_published",
                        publisher.bootstrap_pending(tenant, &pending, unix_ms, check)?,
                    ),
                    BootstrapStep::InitializePending { .. } => (
                        "pending_initialized",
                        publisher.controller_pending(
                            tenant,
                            &pending,
                            true,
                            unix_ms,
                            check,
                            confirm_decisions,
                        )?,
                    ),
                    BootstrapStep::RenewPending { .. } => (
                        "pending_renewed",
                        publisher.controller_pending(
                            tenant,
                            &pending,
                            false,
                            unix_ms,
                            check,
                            confirm_decisions,
                        )?,
                    ),
                    _ => return Err(mismatch()),
                };
                let (current, version) = publisher.source().read()?;
                check(&current)?;
                if version.trim().is_empty() || publisher.source().read()?.1 != version {
                    return Err(proof_refused());
                }
                let (observed, _) =
                    publisher.observe_pending(tenant, &pending, &current, unix_ms)?;
                confirm_decisions()?;
                if serde_json::to_vec(&observed).map_err(internal)?
                    != serde_json::to_vec(&written).map_err(internal)?
                {
                    return Err(proof_refused());
                }
                Ok(Outcome::Plan(json!({
                    "stage":stage, "admission":"pending", "activated":false, "deployable":false,
                    "generation":written.source_generation(), "witness_revision":written.witness_revision(),
                })))
            };
            let plan = match step {
                BootstrapStep::WriterPlan { .. }
                | BootstrapStep::ReviewWriterPaired(_)
                | BootstrapStep::ApproveWriterPaired(_)
                | BootstrapStep::ReviewSizingPaired { .. }
                | BootstrapStep::ApproveWriter { .. }
                | BootstrapStep::ApproveDeployment { .. }
                | BootstrapStep::PreflightWriter(_)
                | BootstrapStep::DeliverWriter(_)
                | BootstrapStep::PublishPending { .. }
                | BootstrapStep::InitializePending { .. }
                | BootstrapStep::RenewPending { .. }
                | BootstrapStep::CapacityRequirements { .. }
                | BootstrapStep::MeasureCapacity { .. }
                | BootstrapStep::MeasureImage { .. }
                    if live == record.as_ref() && live.phase == authority::Phase::Recovering =>
                {
                    let draft = review(&before.etag)?;
                    let preview = || preview(&draft);
                    let approval_mode = match step {
                        BootstrapStep::ApproveWriter {
                            approval,
                            controller_pending,
                            ..
                        } => {
                            if *approval != draft {
                                return Err(approval_mismatch());
                            }
                            Some(*controller_pending)
                        }
                        BootstrapStep::ApproveWriterPaired(decision) => {
                            if decision.review != preview() {
                                return Err(approval_mismatch());
                            }
                            Some(decision.controller_pending)
                        }
                        _ => None,
                    };
                    if let Some(controller_pending) = approval_mode {
                        recheck()?;
                        confirm_decisions()?;
                        draft.record(ops, intent, controller_pending)?;
                        recheck()?;
                        confirm_decisions()?;
                        return Ok(Outcome::ConfigurationApproved);
                    }
                    if let Some(held) = &held {
                        let controller = check_mode(&draft, &held.0)?;
                        let local_configuration = match step {
                            BootstrapStep::ReviewSizingPaired { decision, .. } => Some(decision),
                            _ => self.local_capacity.map(|local| &local.configuration),
                        };
                        if let Some(decision) = local_configuration
                            && (decision.controller_pending != controller
                                || decision.review != preview())
                        {
                            return Err(approval_mismatch());
                        }
                        if let BootstrapStep::InitializePending {
                            approval_sha256, ..
                        } = step
                        {
                            if !controller || *approval_sha256 != sha256_hex(&held.0) {
                                return Err(approval_mismatch());
                            }
                            let validate = || {
                                recheck()?;
                                check_approval()?;
                                if ops
                                    .get(&ops.name(op, delivery::SUCCESSOR_INTENT))?
                                    .is_some()
                                {
                                    return Err(initialization_spent());
                                }
                                confirm_decisions()
                            };
                            validate()?;
                            let key = ops.name(op, INITIALIZATION);
                            let bytes = initialization_bytes(approval_sha256, &held.1)?;
                            // Spend before touching the projection. Readback of an
                            // ambiguous create never authorizes another attempt.
                            let version = ops
                                .create_version(&key, &bytes)?
                                .filter(|etag| !etag.trim().is_empty())
                                .ok_or_else(initialization_spent)?;
                            let spent = (bytes, version);
                            return write_pending(&|| {
                                validate()?;
                                if ops.get(&key)?.as_ref() != Some(&spent) {
                                    return Err(initialization_spent());
                                }
                                Ok(())
                            });
                        }
                        if controller && matches!(step, BootstrapStep::PublishPending { .. }) {
                            return Err(approval_mismatch());
                        }
                        if matches!(
                            step,
                            BootstrapStep::PublishPending { .. }
                                | BootstrapStep::RenewPending { .. }
                        ) {
                            return write_pending(&|| {
                                recheck()?;
                                check_approval()
                            });
                        }
                        let (key, restore) = seed_restore()?;
                        let deployment_draft = |file: &CapacityFile, record_sha256: &str| {
                            let projection = runtime::successor::expected_projection(
                                &plan,
                                deployment,
                                file.file_sha256.clone(),
                            )?;
                            let approval = deployment::Approval::draft(
                                intent,
                                held,
                                &plan,
                                record_sha256,
                                file,
                                &projection,
                            )?;
                            Ok::<_, ApiError>((approval, projection))
                        };
                        let reproduce =
                            |approval: &deployment::Approval,
                             record: &str,
                             measurement_line: &str| {
                                let capacity = approval.reproduce(
                                    record,
                                    measurement_line,
                                    restore,
                                    growth,
                                    consumption_allowance(&plan["body"])?,
                                )?;
                                let mounted = prepare(&capacity)?;
                                let (review, _) =
                                    deployment_draft(&capacity, &sha256_hex(record.as_bytes()))?;
                                if review != *approval {
                                    return Err(deployment::changed());
                                }
                                Ok((mounted, capacity))
                            };
                        let confirm = || {
                            recheck()?;
                            check_approval()
                        };
                        if let BootstrapStep::ApproveDeployment {
                            record,
                            measurement_line,
                            approval,
                            ..
                        } = step
                        {
                            reproduce(approval, record, measurement_line)?;
                            confirm()?;
                            let result = approval.record(ops, intent)?;
                            confirm()?;
                            return Ok(Outcome::Plan(result));
                        }
                        if let BootstrapStep::PreflightWriter(input)
                        | BootstrapStep::DeliverWriter(input) = step
                        {
                            let retained = deployment::Reviewed::load(ops, intent)?;
                            let (mounted, capacity) = reproduce(
                                &retained.approval,
                                &input.record,
                                &input.measurement_line,
                            )?;
                            let writer = delivery::Successor {
                                original: &original,
                                loaded: &loaded,
                                profile: &profile,
                                body: &plan["body"],
                                files: &mounted,
                                pending: &self.pending(seed),
                            };
                            let expected = &input.deployment_approval_sha256;
                            if matches!(step, BootstrapStep::PreflightWriter(_)) {
                                let Some(Platform::Preflight(source)) = platform else {
                                    return Err(conflict(
                                        "qualification_missing",
                                        "no successor preflight source",
                                    ));
                                };
                                return retained
                                    .preflight(ops, expected, source, &writer, confirm)
                                    .map(Outcome::Plan);
                            }
                            let admission = match platform {
                                Some(Platform::Pending {
                                    prepared,
                                    review_version,
                                    work_dir,
                                }) => {
                                    if receipt.head.sequence != 0
                                        || !controller
                                        || consumption_allowance(writer.body())? < 2 << 30
                                        || capacity.measurement_profile_id
                                            != image::capacity::PENDING_PROFILE
                                    {
                                        return Err(deployment::unqualified());
                                    }
                                    Some(Admission::pending(
                                        prepared,
                                        expected,
                                        review_version,
                                        &custody,
                                        work_dir,
                                        &capacity,
                                    ))
                                }
                                #[cfg(all(test, target_os = "linux"))]
                                Some(Platform::Delivery(admission)) => Some(admission),
                                _ => None,
                            };
                            return retained
                                .dispatch(ops, expected, admission, writer, publisher, confirm)
                                .map(Outcome::Plan);
                        }
                        let scratch = match step {
                            BootstrapStep::MeasureCapacity {
                                work_dir,
                                scratch_bytes,
                                ..
                            }
                            | BootstrapStep::MeasureImage {
                                work_dir,
                                scratch_bytes,
                                ..
                            } => {
                                if !work_dir.is_absolute() {
                                    return Err(invalid("work_dir must be an absolute path"));
                                }
                                Some((work_dir, *scratch_bytes))
                            }
                            _ => None,
                        };
                        let sized = capacity(
                            &plan["body"],
                            &restore,
                            growth,
                            scratch.map(|(_, bytes)| bytes),
                        )?;
                        if matches!(
                            step,
                            BootstrapStep::ReviewSizingPaired { compute: true, .. }
                        ) {
                            let Some(Platform::Preflight(source)) = platform else {
                                return Err(mismatch());
                            };
                            let launch = delivery::Compute {
                                operation: op,
                                writer: &draft.app_resource_id,
                                body: &plan["body"],
                            };
                            let peak = deployment::compute_peak(ops, source, &launch, confirm)?;
                            return Ok(Outcome::Plan(json!({
                                "epoch":live.epoch, "qualified":false, "deployable":false,
                                "authority_revision":live.revision,
                                "approval_sha256":sha256_hex(&held.0),
                                "peak":peak,
                            })));
                        }
                        if live_sizing {
                            let peak = |phase: &str| {
                                json!({
                                    "additional_bytes":sized[phase]["additional_bytes"],
                                    "additional_inodes":sized[phase]["additional_inodes"],
                                })
                            };
                            let result = json!({
                                "epoch":live.epoch, "qualified":false, "deployable":false,
                                "authority_revision":live.revision,
                                "approval_sha256":sha256_hex(&held.0),
                                "emptydir_allowance_bytes":sized["writer"]["emptydir_allowance_bytes"],
                                "restore_floor_bytes":sized["restore"]["floor_bytes"],
                                "writer_floor_bytes":sized["writer_floor_bytes"],
                                "minimum_budget_bytes":sized["minimum_budget_bytes"],
                                "before_download":peak("before_download"),
                                "before_claim":peak("before_claim"),
                            });
                            confirm()?;
                            return Ok(Outcome::Plan(result));
                        }
                        let requirements = json!({
                            "stage":"capacity_requirements",
                            "schema":"vlite.seed-successor-capacity/1",
                            "deployable":false, "qualified":false, "blockers":plan["blockers"],
                            "app_resource_id":draft.app_resource_id,
                            "config_digest":draft.config_digest, "receipt":sealed,
                            "binding_sha256":draft.binding_sha256,
                            "approval_sha256":sha256_hex(&held.0),
                            "phase_two_id":done.phase_two_id,
                            "authority_revision":live.revision, "base":receipt.head,
                            "archive_policy_sha256":input.policy.sha256,
                            "writer":sized["writer"], "restore":sized["restore"],
                            "first_publication":sized["first_publication"],
                            "first_write":sized["first_write"],
                            "before_download":sized["before_download"],
                            "before_claim":sized["before_claim"],
                            "writer_floor_bytes":sized["writer_floor_bytes"],
                            "minimum_budget_bytes":sized["minimum_budget_bytes"],
                            "restart_metadata_bytes":ClaimedAttempt::RESTART_METADATA_BYTES,
                            "headroom_bytes":sized["headroom_bytes"],
                            "next_step":"retain custody; measure and qualify the encrypted writer against these requirements; no writer was deployed",
                        });
                        if let Some((work_dir, budget)) = scratch {
                            let trial = if let BootstrapStep::MeasureCapacity {
                                approval_sha256,
                                record,
                                record_sha256,
                                binary_sha256,
                                ..
                            } = step
                            {
                                if *approval_sha256 != sha256_hex(&held.0) {
                                    return Err(approval_mismatch());
                                }
                                Some(crate::server::writer_authority::CapacityTrial {
                                    record,
                                    record_sha256,
                                    binary_sha256,
                                    growth,
                                    allowance: consumption_allowance(&plan["body"])?,
                                })
                            } else {
                                None
                            };
                            recheck()?;
                            check_approval()?;
                            if self.local_capacity.is_some() {
                                local_transfer::Trial::check_work(&custody, work_dir)?;
                            }
                            let mut attempt = None;
                            let before_pin = || {
                                if self.local_capacity.is_some() {
                                    confirm()?;
                                    attempt = Some(local_transfer::Trial::begin(&custody, op)?);
                                }
                                Ok::<_, ApiError>(unix_ms())
                            };
                            let (exercise, candidate) =
                                crate::server::writer_authority::measure_encrypted_image(
                                    &sets, &before, &key, work_dir, budget, before_pin, trial,
                                )
                                .map_err(measurement_failed)?;
                            let mut report = json!({
                                "stage":"image_measured", "qualified":false, "deployable":false,
                                "requirements":requirements, "exercise":exercise,
                            });
                            if let BootstrapStep::MeasureCapacity { record_sha256, .. } = step {
                                if bootstrap::confirmed_seed(&input, seed, &original)?.0 != receipt
                                {
                                    return Err(mismatch());
                                }
                                let capacity = candidate.ok_or_else(mismatch)?;
                                if exercise["capacity_trial"]["capacity_file_sha256"]
                                    != capacity.file_sha256
                                {
                                    return Err(mismatch());
                                }
                                let mount = prepare(&capacity)?;
                                report["stage"] = json!("capacity_measured");
                                report["runtime_files"] = Value::Array(
                                    mount.iter().map(|file| json!({
                                        "path": file.filename, "secretRef": file.secret_name,
                                        "bytes": file.bytes.len(), "sha256": sha256_hex(&file.bytes)
                                    })).collect()
                                );
                                let (review, projection) =
                                    deployment_draft(&capacity, record_sha256)?;
                                report["expected_writer_projection"] = projection;
                                report["deployment_draft"] =
                                    serde_json::to_value(review).map_err(internal)?;
                            }
                            if let (Some(attempt), Some(local)) = (attempt, self.local_capacity) {
                                let result = json!({
                                    "schema":"vlite.local-writer-measured/1",
                                    "operation_id":op, "tenant_id":tenant,
                                    "capacity_sha256":local.capacity.digest,
                                    "bootstrap":report,
                                });
                                attempt.publish(&custody, op, &result, confirm)?;
                            }
                            report
                        } else {
                            requirements
                        }
                    } else if matches!(step, BootstrapStep::ReviewWriterPaired(_)) {
                        preview()
                    } else {
                        json!({
                            "stage":"writer_plan","epoch":done.epoch,"phase_two_id":done.phase_two_id,
                            "receipt":sealed,"authority_revision":live.revision,"plan":plan,
                            "approval_draft":draft
                        })
                    }
                }
                BootstrapStep::ReaderPlan { .. }
                | BootstrapStep::RenewPending { .. }
                | BootstrapStep::ProbeWriter { .. } => {
                    use crate::server::reader_apply::enrollment;
                    if live.epoch != record.epoch
                        || live.scope_id != target.scope_id
                        || live.lineage != target.lineage
                        || live.installation_id != target.installation_id
                        || live.base != record.base
                        || live.binding.is_some()
                        || live.writer_profile != record.writer_profile
                        || live.writer_id.is_none()
                    {
                        return Err(mismatch());
                    }
                    // Claim precedes the first baseline. Never renew in that gap.
                    if live_renewal
                        && live.phase == authority::Phase::Recovering
                        && live.head.is_none()
                    {
                        return Err(writer_transition());
                    }
                    if live.phase != authority::Phase::Serving || live.head.is_none() {
                        return Err(mismatch());
                    }
                    let file = |name: &str| {
                        files
                            .iter()
                            .find(|file| file.filename == name)
                            .map(|file| file.bytes.as_slice())
                            .ok_or_else(mismatch)
                    };
                    let (reader_plan, verified) =
                        if let BootstrapStep::ReaderPlan { reader, .. } = step {
                            let keys = serde_json::from_slice(file(runtime::VERIFY)?)
                                .map_err(|_| mismatch())?;
                            let (plan, verified) =
                                reader.plan(ops, intent, &target, keys, &sets, &record)?;
                            (Some((plan, reader.capacity_bytes)), verified)
                        } else {
                            let verified = enrollment::verify(
                                &sets,
                                &bound.archive.prefix,
                                file(runtime::ARCHIVE)?,
                                enrollment::Expect {
                                    lifecycle: Some(record.as_ref().clone()),
                                    route_binding_generation: 0,
                                },
                            )?;
                            (None, verified)
                        };
                    let draft = review(&verified.target().source_etag)?;
                    let claim = verified.writer_claim();
                    if claim.attempt.target != bound.archive {
                        return Err(approval_mismatch());
                    }
                    if verified.binding().authority_etag != before.etag {
                        return Err(if live_renewal {
                            writer_transition()
                        } else {
                            approval_mismatch()
                        });
                    }
                    check_mode(&draft, &held.as_ref().ok_or_else(approval_mismatch)?.0)?;
                    let installed = sets.installed_archive(live)?;
                    let captured = &installed.manifest.manifest.policy;
                    // The writer timestamps the policy when it configures
                    // its new runtime; the reviewed document has no timestamp.
                    let mut reviewed = input.policy.clone();
                    reviewed.revision_unix_ms = captured.revision_unix_ms;
                    if captured.revision_unix_ms.is_none() || *captured != reviewed {
                        return Err(approval_mismatch());
                    }
                    let (_, restore) = seed_restore()?;
                    let allowance = consumption_allowance(&plan["body"])?;
                    let capacity = || {
                        claimed_capacity(
                            &sets,
                            claim,
                            live.claimed_unix_ms,
                            &restore,
                            growth,
                            allowance,
                        )
                    };
                    let (claimed, replica) = capacity()?;
                    prepare(&claimed)?;
                    let expected = runtime::successor::expected_projection(
                        &plan,
                        deployment,
                        claimed.file_sha256.clone(),
                    )?;
                    let reviewed = deployment::Reviewed::load(ops, intent)?;
                    let confirm_delivery = || {
                        reviewed.confirm_claim(
                            ops,
                            intent,
                            held.as_ref().ok_or_else(approval_mismatch)?,
                            &plan,
                            &claimed,
                            &expected,
                        )
                    };
                    confirm_delivery()?;
                    if let Some((mut reader_plan, bytes)) = reader_plan {
                        // FirstReader copies the same CPU and memory pair into each replica.
                        installed.check_initial_follower(
                            header.as_deref().ok_or_else(mismatch)?,
                            bytes,
                            allowance,
                        )?;
                        verified.reverify(&sets)?;
                        confirm_delivery()?;
                        if matches!(
                            step,
                            BootstrapStep::ReaderPlan {
                                require_pending: true,
                                ..
                            }
                        ) {
                            let (snapshot, _) = d.objects().read()?;
                            self.check_slot(ops, &snapshot, seed)?;
                            publisher()?.observe_pending(
                                tenant,
                                &self.pending(seed),
                                &snapshot,
                                unix_ms,
                            )?;
                        }
                        reader_plan["expected_writer_projection"] = expected;
                        reader_plan
                    } else {
                        let confirm_writer = || {
                            recheck()?;
                            check_approval()?;
                            confirm_delivery()?;
                            verified.reverify(&sets)?;
                            let (current, seen_replica) = capacity()?;
                            if seen_replica != replica
                                || current.bytes() != claimed.bytes()
                                || sets.installed_manifest(live)? != installed.head.manifest_sha256
                            {
                                return Err(proof_refused());
                            }
                            Ok(())
                        };
                        if matches!(step, BootstrapStep::RenewPending { .. }) {
                            return write_pending(&confirm_writer);
                        }
                        let signer = custody.recorded_validator(ops, tenant)?;
                        let evidence = probe::Expected {
                            activation: activation::Witness::observed(
                                activation::Inputs {
                                    binding: &binding,
                                    handoff: &handoff,
                                    journal: &journal,
                                    receipt: &sealed,
                                    record: &record,
                                    configuration: held.as_ref().ok_or_else(approval_mismatch)?,
                                    delivery: reviewed.delivery_binding(ops, intent)?,
                                },
                                &original,
                                &verified,
                                &guard,
                                &version,
                            )?,
                            authority: &authority,
                            enrollment: reader_inputs::CredentialEnrollment {
                                port: &sets,
                                verified: &verified,
                            },
                            manifest: &installed.head.manifest_sha256,
                            app: &draft.app_resource_id,
                            replica: replica.as_deref().ok_or_else(proof_refused)?,
                            body: &plan["body"],
                            epoch: live.epoch,
                            claim: &verified.target().receipt_sha256,
                            projection: &expected,
                            seed,
                        };
                        let report = open_probe()?.observe(
                            self,
                            d,
                            &publisher()?,
                            &signer.signer,
                            &evidence,
                            confirm_writer,
                        )?;
                        return Ok(Outcome::Plan(report));
                    }
                }
                _ => return Err(mismatch()),
            };
            recheck()?;
            check_approval()?;
            return Ok(Outcome::Plan(plan));
        }
        if authority.read()?.record != *record {
            return Err(mismatch());
        }
        ops.settle_fenced(op, &fence, 3, &sealed)?;
        Ok(Outcome::Transferred(done))
    }
}

fn seed_report(
    observed: &authority::Observed,
    target: &TargetBinding,
    receipt: &PublishReceipt,
) -> Result<LossReport, ApiError> {
    let record = &observed.record;
    if receipt.epoch != 1
        || record.epoch != 1
        || record.phase != authority::Phase::Serving
        || record.writer_profile != Some(WriterProfile::DisposableV1)
        || record.binding.is_some()
        || record.scope_id != target.scope_id
        || record.installation_id != target.installation_id
        || record.lineage != target.lineage
        || record.writer_id.as_ref() != Some(&receipt.writer_id)
        || record.head.as_ref() != Some(&receipt.head)
        || record.base.is_some()
    {
        return Err(mismatch());
    }
    failover::report_from(observed, None, None).map_err(|_| mismatch())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_sizing_uses_its_own_consumption_tier_and_layout() {
        let (volumes, mounts) = aca::reader_token_layout(1);
        let mut body = json!({"properties":{"template":{
            "containers":[{"volumeMounts":mounts,"resources":{"cpu":0.25,"memory":"0.5Gi"}}],
            "volumes":volumes
        }}});
        assert_eq!(reader_allowance(&body).unwrap(), 1 << 30);
        let resources = "/properties/template/containers/0/resources";
        *body.pointer_mut(resources).unwrap() = json!({"cpu":1,"memory":"2Gi"});
        assert_eq!(reader_allowance(&body).unwrap(), 4 << 30);
        for invalid in [
            json!({"cpu":1,"memory":"1Gi"}),
            json!({"cpu":0.75,"memory":"1.5Gi"}),
            json!({"cpu":1,"memory":"2Gi","ephemeralStorage":"4Gi"}),
        ] {
            let mut changed = body.clone();
            *changed.pointer_mut(resources).unwrap() = invalid;
            assert_eq!(
                reader_allowance(&changed).unwrap_err().code,
                "reader_capacity_unsupported"
            );
        }
        let mut changed = body.clone();
        changed["properties"]["workloadProfileName"] = json!("D4");
        assert!(reader_allowance(&changed).is_err());
        changed = body.clone();
        changed["properties"]["template"]["initContainers"] = json!([{"name":"extra"}]);
        assert!(reader_allowance(&changed).is_err());
        body["properties"]["template"]["volumes"][2]["storageType"] = json!("AzureFile");
        assert!(reader_allowance(&body).is_err());
    }
}
