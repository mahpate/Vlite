//! First writer handoff under the encrypted create's original reservation.
use super::*;
use crate::server::{
    authority::WriterProfile,
    backup_policy::Admitted,
    cloud_backup::{Sets, Target},
    failover::{
        self, LossReport,
        operations::phase_two::lifecycle::{self, Stage, TransferRun, Transferred},
    },
    serve_mode::unix_ms,
};
use bootstrap::{Publish, PublishReceipt};

const BOOTSTRAP: &str = "seed-bootstrap";
const TRANSFER: &str = "seed-bootstrap-transfer";

pub(in crate::server::tenant_provisioning) fn started(journal: &Journal) -> bool {
    journal
        .steps
        .iter()
        .any(|step| step.action.operation == BOOTSTRAP)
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

/// Explicit opt-in to the offline handoff, not approval to run the
/// retained installer's Azure Files launch as a disposable writer.
pub(in crate::server::tenant_provisioning) struct Request<'a> {
    pub intent: &'a Intent,
    pub generation: u64,
    pub validator: &'a str,
    pub policy: &'a Admitted,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) enum BootstrapStep {
    Publish {},
    Transfer {
        acknowledgement: TransferAcknowledgement,
    },
    WriterPlan {
        acknowledgement: TransferAcknowledgement,
    },
    ApproveWriter {
        acknowledgement: TransferAcknowledgement,
        approval: WriterApproval,
    },
    ReaderPlan {
        acknowledgement: TransferAcknowledgement,
        reader: reader_inputs::FirstReader,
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
    fn record(&self, ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
        let name = ops.name(&intent.operation_id, "successor-approval.json");
        let bytes = serde_json::to_vec(&json!({
            "schema":"vlite.seed-successor-approval/1",
            "operation_id":intent.operation_id, "request_digest":intent.request_digest,
            "tenant_id":intent.tenant_id, "approval":self
        }))
        .map_err(internal)?;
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

impl Request<'_> {
    fn check_slot(
        &self,
        ops: &Operations,
        state: &Snapshot,
        seed: &SeedReceipt,
    ) -> Result<(), ApiError> {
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
        delivery::check_installer_grant(state, intent, &grant)
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::server::tenant_provisioning) fn run_over(
        &self,
        d: &Deployments,
        ack: Option<&TransferAcknowledgement>,
        connect: impl FnOnce(&Target) -> Result<Sets, ApiError>,
    ) -> Result<Outcome, ApiError> {
        let step = match ack {
            Some(ack) => BootstrapStep::Transfer {
                acknowledgement: ack.clone(),
            },
            None => BootstrapStep::Publish {},
        };
        self.execute(d, &step, connect)
    }

    pub(in crate::server::tenant_provisioning) fn execute(
        &self,
        d: &Deployments,
        step: &BootstrapStep,
        connect: impl FnOnce(&Target) -> Result<Sets, ApiError>,
    ) -> Result<Outcome, ApiError> {
        let ack = match step {
            BootstrapStep::Publish {} => None,
            BootstrapStep::Transfer { acknowledgement }
            | BootstrapStep::WriterPlan { acknowledgement }
            | BootstrapStep::ApproveWriter {
                acknowledgement, ..
            }
            | BootstrapStep::ReaderPlan {
                acknowledgement, ..
            } => Some(acknowledgement),
        };
        let planning = matches!(
            step,
            BootstrapStep::WriterPlan { .. }
                | BootstrapStep::ApproveWriter { .. }
                | BootstrapStep::ReaderPlan { .. }
        );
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
        let _guard = lock.lock().map_err(internal)?;
        let ops = d.ops();
        let (loaded, profile, _) = archive_target::linked_writer(ops, deployment)?;
        if loaded.intent != *intent {
            return Err(mismatch());
        }
        profile.require_bound_creates(op)?;
        let body = profile.installer_body(op).ok_or_else(mismatch)?;
        let bound = delivery::bound_installer(ops, &loaded, &profile, body)?;
        let policy = &self.policy.policy;
        if policy.disposable_writer.is_none()
            || policy.target != bound.archive
            || policy.validate().is_err()
        {
            return Err(mismatch());
        }
        let envs = delivery::environments(body);
        let [environment] = envs.as_slice() else {
            return Err(mismatch());
        };
        let fence = admin::seed_fence(ops, op)?;
        let handoff = published(ops, d.handoff()?, op)?;
        let seed = &handoff.receipt;
        let custody = d.custody()?;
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
            custody.original(ops, &loaded, &profile, None)
        };
        let original = check()?;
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
        let journal = ops.journal(op)?;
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
            let settled = matches!(
                ops.record_fenced(op, &fence, &action)?,
                Decision::Settled(2)
            );
            // Marking follows durable receipt publication. Even a lost
            // journal settlement cannot justify repairing either artifact.
            let (binding, receipt) = if settled || profiled {
                (
                    bound_target()?,
                    bootstrap::confirmed_seed(&input, seed, &original)?,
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
        let receipt = bootstrap::confirmed_seed(&input, seed, &original)?;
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
            check()?;
            if bound_target()? != binding || owner()? != version {
                return Err(mismatch());
            }
            Ok(())
        };
        confirm()?;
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
        if bootstrap::confirmed_seed(&input, seed, &original)? != receipt {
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
            let recheck = || {
                confirm()?;
                if ops.journal(op)? != journal
                    || custody.recorded_files(ops, &bound)? != files
                    || !matches!(landed()?, Stage::Landed { receipt, record: current, .. } if receipt == sealed && current == record)
                    || guards.version()?.as_ref() != Some(&guard)
                    || authority.read()? != before
                {
                    return Err(mismatch());
                }
                Ok(())
            };
            let plan = match step {
                BootstrapStep::WriterPlan { .. } | BootstrapStep::ApproveWriter { .. }
                    if live == record.as_ref() && live.phase == authority::Phase::Recovering =>
                {
                    let plan = runtime::successor::plan(intent, &profile, &bound, policy, &files)?;
                    if plan["app_resource_id"] != target.app_resource_id
                        || plan["projection_sha256"]["archive-policy.json"] != input.policy.sha256
                    {
                        return Err(mismatch());
                    }
                    let draft = WriterApproval {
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
                            &before.etag,
                            live,
                            original.writer_binding(),
                            &plan["schema"],
                            &plan["body"],
                            &plan["projection_sha256"],
                        ))?,
                    };
                    if let BootstrapStep::ApproveWriter { approval, .. } = step {
                        if *approval != draft {
                            return Err(conflict(
                                "successor_approval_mismatch",
                                "review the current writer plan for this unclaimed transfer",
                            ));
                        }
                        recheck()?;
                        draft.record(ops, intent)?;
                        recheck()?;
                        return Ok(Outcome::ConfigurationApproved);
                    }
                    json!({
                        "stage":"writer_plan","epoch":done.epoch,"phase_two_id":done.phase_two_id,
                        "receipt":sealed,"authority_revision":live.revision,"plan":plan,
                        "approval_draft":draft
                    })
                }
                BootstrapStep::ReaderPlan { reader, .. } => {
                    if live.epoch != record.epoch
                        || live.scope_id != target.scope_id
                        || live.lineage != target.lineage
                        || live.installation_id != target.installation_id
                        || live.base != record.base
                        || live.binding.is_some()
                        || live.writer_profile != record.writer_profile
                        || live.phase != authority::Phase::Serving
                        || live.writer_id.is_none()
                        || live.head.is_none()
                    {
                        return Err(mismatch());
                    }
                    sets.installed_manifest(live)?;
                    let bundle = files
                        .iter()
                        .find(|file| file.filename == runtime::VERIFY)
                        .ok_or_else(mismatch)?;
                    let keys = serde_json::from_slice(&bundle.bytes).map_err(|_| mismatch())?;
                    reader.plan(ops, intent, &target, keys, &sets, &record)?
                }
                _ => return Err(mismatch()),
            };
            recheck()?;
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
