//! Operator-only first writer selection. HTTP review never authorizes transfer.
use super::*;
use crate::server::{
    backup_policy::{Admitted, Policy},
    cloud_backup::{AuthMode, Sets, Target, azure},
};
use seed::custody::first_writer::{BootstrapStep as Step, Outcome, Platform, Probe, Request};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    request_digest: String,
    expected_lifecycle_generation: u64,
    validator: String,
    policy: Policy,
    ack_irreversible: bool,
    step: Step,
}

/// Common reviewed inputs, without authority to select a bootstrap step.
pub(super) struct Review {
    pub(super) request_digest: String,
    generation: u64,
    validator: String,
    policy: Admitted,
}

impl Review {
    fn checked(input: Input) -> Result<(Self, Step), &'static str> {
        if !input.ack_irreversible
            || !is_hex(&input.request_digest, 64)
            || input.expected_lifecycle_generation == 0
            || !ready::validator_valid(&input.validator)
            || input.policy.disposable_writer.is_none()
            || input.policy.validate().is_err()
        {
            return Err(
                "a writer grant needs the original create, validator, irreversible selection and disposable policy",
            );
        }
        let review = Self {
            request_digest: input.request_digest,
            generation: input.expected_lifecycle_generation,
            validator: input.validator,
            policy: Admitted {
                policy: input.policy,
                revision: None,
            },
        };
        if review.managed_writer().is_none() {
            return Err("a writer grant needs a dedicated managed writer on the default endpoint");
        }
        Ok((review, input.step))
    }

    pub(super) fn managed_writer(&self) -> Option<&str> {
        let target = &self.policy.policy.target;
        let client = target.client_id.as_deref()?;
        (target.auth == AuthMode::ManagedIdentity
            && target.endpoint.is_none()
            && reader_inputs::guid(client)
            && client != "00000000-0000-0000-0000-000000000000")
            .then_some(client)
    }

    fn request<'a>(&'a self, intent: &'a Intent) -> Result<Request<'a>, ApiError> {
        if intent.request_digest != self.request_digest {
            return Err(state_invalid());
        }
        Ok(Request {
            intent,
            generation: self.generation,
            validator: &self.validator,
            policy: &self.policy,
        })
    }
}

pub(super) struct Publication {
    pub(super) review: Review,
}

impl Publication {
    pub(super) fn new(input: Input) -> Result<Self, &'static str> {
        let (review, Step::Publish {}) = Review::checked(input)? else {
            return Err("the request step must be publish");
        };
        Ok(Self { review })
    }

    pub(super) fn publish(
        &self,
        d: &Deployments,
        log: Option<&audit::Log>,
        operation: &str,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<(), ApiError> {
        let intent = load(d, operation)?;
        let request = self.review.request(&intent)?;
        if !audit_event(
            log,
            action_event(
                "worker:writer-publication",
                operation,
                "bootstrap-writer-publish",
            ),
        ) {
            return Err(internal("cannot audit the first writer publication"));
        }
        match request.execute(
            d,
            &Step::PublishPaired,
            None,
            connect,
            || Err(proof_refused()),
            None,
        )? {
            Outcome::Published(_) => Ok(()),
            _ => Err(state_invalid()),
        }
    }
}

/// A rejected decision must be withdrawn before another attempt. Never
/// re-audit or download the encrypted seed on every tick for a stale file.
#[derive(Default)]
pub(super) struct TransferWatch {
    refused: bool,
}

impl TransferWatch {
    pub(super) fn poll(
        &mut self,
        d: &Deployments,
        log: Option<&audit::Log>,
        operation: &str,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<bool, ApiError> {
        let directory = d.custody()?;
        if self.refused {
            if seed::custody::first_writer::LocalTransfer::absent(&directory, operation)? {
                self.refused = false;
                log_stderr(
                    "info",
                    "tenant_provisioning",
                    json!({
                        "event":"tenant_writer_transfer_waiting","operation_id":operation
                    })
                    .to_string(),
                );
            }
            return Ok(false);
        }
        let result = local_transfer(d, &directory, log, operation, connect);
        self.refused = result.is_err();
        result
    }
}

fn local_transfer(
    d: &Deployments,
    directory: &seed::custody::Directory,
    log: Option<&audit::Log>,
    operation: &str,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<bool, ApiError> {
    let grants = d.writer_publications.as_ref().ok_or_else(state_invalid)?;
    let grant = grants
        .approvals
        .get(operation)
        .filter(|_| grants.local_transfers.contains(operation))
        .ok_or_else(state_invalid)?;
    let Some(approval) = seed::custody::first_writer::LocalTransfer::read(directory, operation)?
    else {
        return Ok(false);
    };
    let intent = load(d, operation)?;
    approval.check(&intent)?;
    let request = grant.review.request(&intent)?;
    let mut event = action_event(
        "operator:local-writer-transfer",
        operation,
        "bootstrap-writer-transfer",
    );
    event["approval_sha256"] = json!(approval.digest);
    let audit_failed = || internal("cannot audit the local first writer transfer");
    log.ok_or_else(audit_failed)?
        .append(event, true)
        .map_err(|_| audit_failed())?;
    match request.execute(
        d,
        &Step::TransferPaired(approval),
        None,
        connect,
        || Err(proof_refused()),
        None,
    )? {
        Outcome::Transferred(_) => Ok(true),
        _ => Err(state_invalid()),
    }
}

/// A renewal can use the reviewed acknowledgement, but cannot transfer.
pub(super) struct Renewal {
    pub(super) review: Review,
    acknowledgement: TransferAcknowledgement,
}

impl Renewal {
    pub(super) fn new(input: Input) -> Result<Self, &'static str> {
        let (review, Step::RenewPending { acknowledgement }) = Review::checked(input)? else {
            return Err("the request step must be renew_pending");
        };
        if !is_hex(&acknowledgement.report_id, 64)
            || acknowledgement.expected_epoch != DecimalU64::from(1)
            || !is_hex(&acknowledgement.expected_revision, 32)
        {
            return Err("renew_pending needs the epoch-one acknowledgement");
        }
        Ok(Self {
            review,
            acknowledgement,
        })
    }
}

const RENEWAL_ACTOR: &str = "worker:writer-renewal";

/// A separate startup grant may spend one initialization attempt. Even a
/// lost response leaves only ordinary, predecessor-bound renewal on restart.
pub(super) fn refresh(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    renewal: &Renewal,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<(), ApiError> {
    if let Some(digest) = d.writer_initializations.get(operation)
        && seed::custody::first_writer::initialization_unused(&d.ops, operation)?
    {
        let intent = load(d, operation)?;
        let request = renewal.review.request(&intent)?;
        if !audit_event(
            log,
            action_event(
                "worker:writer-initialization",
                operation,
                "bootstrap-writer-initialize-pending",
            ),
        ) {
            return Err(internal(
                "cannot audit the initial pending writer admission",
            ));
        }
        return request
            .execute(
                d,
                &Step::InitializePending {
                    acknowledgement: renewal.acknowledgement.clone(),
                    approval_sha256: digest.clone(),
                },
                None,
                connect,
                || Err(proof_refused()),
                None,
            )
            .map(drop);
    }
    renew(d, log, operation, renewal, connect)
}

/// The pending worker's renewal: the operator's exact request through the
/// same checked step, never a probe, publication, transfer or installer.
pub(super) fn renew(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    renewal: &Renewal,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<(), ApiError> {
    let intent = load(d, operation)?;
    let request = renewal.review.request(&intent)?;
    if !audit_event(
        log,
        action_event(RENEWAL_ACTOR, operation, "bootstrap-writer-renew-pending"),
    ) {
        return Err(internal("cannot audit the pending writer renewal"));
    }
    request
        .execute(
            d,
            &Step::RenewPending {
                acknowledgement: renewal.acknowledgement.clone(),
            },
            None,
            connect,
            || Err(proof_refused()),
            None,
        )
        .map(drop)
}

#[cfg(all(test, target_os = "linux"))]
pub(super) struct Loopback {
    pub(super) connect: fn(&Target) -> Result<Sets, ApiError>,
    pub(super) probe: Box<dyn Fn() -> Probe<'static> + Send + Sync>,
}

pub(super) fn controller_archive(
    _d: &Deployments,
    target: &Target,
    controller: &str,
) -> Result<Sets, ApiError> {
    #[cfg(all(test, target_os = "linux"))]
    if let Some(local) = _d.loopback.get() {
        return (local.connect)(target);
    }
    archive(target, controller)
}

pub(super) fn seed_review(
    d: &Deployments,
    intent: &Intent,
    actor: &str,
) -> Result<Value, ApiError> {
    let unbound = || {
        conflict(
            "seed_review_unbound",
            "review requires the original administrator and a matching writer publication approval",
        )
    };
    let op = &intent.operation_id;
    let grants = d.writer_publications.as_ref().ok_or_else(unbound)?;
    let grant = grants
        .approvals
        .get(op)
        .filter(|g| intent.principal == actor && intent.request_digest == g.review.request_digest)
        .ok_or_else(unbound)?;
    let request = grant.review.request(intent)?;
    let result = request
        .execute(
            d,
            &Step::ReviewPaired,
            None,
            |target| controller_archive(d, target, &grants.controller),
            || Err(proof_refused()),
            None,
        )
        .map_err(|error| {
            ApiError::new(
                error.status,
                error.code,
                "could not verify the settled first writer publication",
            )
        })?;
    match result {
        Outcome::Plan(review) => Ok(review),
        _ => Err(state_invalid()),
    }
}

pub(super) fn reader_plan(
    d: &Deployments,
    operation: &str,
    actor: &str,
    reader: reader_inputs::FirstReader,
) -> Result<Value, ApiError> {
    let unbound = || {
        conflict(
            "reader_plan_unbound",
            "planning requires the original administrator and a matching writer renewal",
        )
    };
    let (controller, grants) = d.writer_renewals.as_ref().ok_or_else(unbound)?;
    let renewal = grants.get(operation).ok_or_else(unbound)?;
    let intent = load(d, operation)?;
    if intent.principal != actor || renewal.review.request_digest != intent.request_digest {
        return Err(unbound());
    }
    if reader.identity.client_id.eq_ignore_ascii_case(controller) {
        return Err(invalid("the reader cannot use the controller identity"));
    }
    let step = Step::ReaderPlan {
        acknowledgement: renewal.acknowledgement.clone(),
        reader,
    };
    let result = renewal
        .review
        .request(&intent)?
        .execute(
            d,
            &step,
            None,
            |target| controller_archive(d, target, controller),
            || Err(proof_refused()),
            None,
        )
        .map_err(|error| {
            ApiError::new(
                error.status,
                error.code,
                "could not verify the first reader plan",
            )
        })?;
    match result {
        Outcome::Plan(plan) => Ok(json!({
            "operation_id": operation, "tenant_id": intent.tenant_id, "reader_plan": plan
        })),
        _ => Err(state_invalid()),
    }
}

pub(super) fn ready(
    d: &Deployments,
    operation: &str,
    input: &ReadyRequest,
) -> Result<Value, ApiError> {
    let unbound = || {
        conflict(
            "ready_successor_unbound",
            "the server has no matching pending writer renewal for this operation and validator",
        )
    };
    let (controller, grants) = d.writer_renewals.as_ref().ok_or_else(unbound)?;
    let renewal = grants
        .get(operation)
        .filter(|r| r.review.validator == input.validator)
        .ok_or_else(unbound)?;
    let intent = load(d, operation)?;
    let request = renewal.review.request(&intent)?;
    let step = Step::ProbeWriter {
        acknowledgement: renewal.acknowledgement.clone(),
    };
    let result = request.execute(
        d,
        &step,
        Some(&input.writer_app),
        |target| controller_archive(d, target, controller),
        || {
            #[cfg(all(test, target_os = "linux"))]
            if let Some(local) = d.loopback.get() {
                return Ok((local.probe)());
            }
            Probe::managed(operation, controller)
        },
        None,
    )?;
    match result {
        Outcome::Plan(report) => Ok(report),
        _ => Err(proof_refused()),
    }
}

// The store and the controller identity come from the same file read.
// An emulator control record must never direct a managed-identity write.
pub(super) fn connect(source: &control_state::Source) -> Result<(Deployments, String), String> {
    let target = cloud_recovery::read_target(&source.target_file)
        .map_err(|error| format!("{}: {}", error.code, error.message))?;
    let client = target.client_id.as_deref().unwrap_or_default();
    if target.auth != AuthMode::ManagedIdentity
        || target.endpoint.is_some()
        || source.shared_key_file.is_some()
        || !reader_inputs::guid(client)
        || client == "00000000-0000-0000-0000-000000000000"
    {
        return Err("invalid_target: bootstrap-writer needs a dedicated managed identity on the default Azure endpoint".into());
    }
    let (store, prefix) = azure::connect(&target, None)
        .map_err(|error| format!("{}: {}", error.code, error.message))?
        .coordination();
    let (object, operations) = Deployments::names(&prefix, &source.object);
    Ok((
        Deployments::new(store, &object, &operations),
        client.to_owned(),
    ))
}

pub(super) fn archive(target: &Target, controller: &str) -> Result<Sets, ApiError> {
    if target
        .client_id
        .as_deref()
        .is_none_or(|writer| writer.eq_ignore_ascii_case(controller))
    {
        return Err(invalid("the controller must not be the writer identity"));
    }
    azure::connect(
        &Target {
            client_id: Some(controller.to_owned()),
            ..target.clone()
        },
        None,
    )
}

pub(super) fn managed(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    bytes: &[u8],
    controller: &str,
) -> Result<Value, ApiError> {
    let (directory, _) = d.locked_admin.as_ref().ok_or_else(state_invalid)?;
    let source =
        aca::preflight_evidence::Source::production(directory, Some(controller.to_owned()));
    execute_over(
        d,
        log,
        operation,
        bytes,
        |target| archive(target, controller),
        Some(Platform::Preflight(&source)),
        || Probe::managed(operation, controller),
    )
}

#[cfg(all(test, target_os = "linux"))]
pub(super) fn execute(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    bytes: &[u8],
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<Value, ApiError> {
    execute_over(d, log, operation, bytes, connect, None, || {
        panic!("unexpected ARM probe")
    })
}

pub(super) fn execute_over<'a>(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    bytes: &[u8],
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    platform: Option<Platform<'_>>,
    open_probe: impl FnOnce() -> Result<Probe<'a>, ApiError>,
) -> Result<Value, ApiError> {
    let input: Input = serde_json::from_slice(bytes)
        .map_err(|_| invalid("the request file is not a valid bootstrap-writer request"))?;
    let intent = load(d, operation)?;
    if !input.ack_irreversible || input.request_digest != intent.request_digest {
        return Err(invalid(
            "acknowledge irreversible bootstrap of this exact create request",
        ));
    }
    let policy = Admitted {
        policy: input.policy,
        revision: None,
    };
    let request = Request {
        intent: &intent,
        generation: input.expected_lifecycle_generation,
        validator: &input.validator,
        policy: &policy,
    };
    let action = match &input.step {
        Step::Publish {} => "bootstrap-writer-publish",
        Step::PublishPaired
        | Step::ReviewPaired
        | Step::TransferPaired(_)
        | Step::InitializePending { .. } => {
            return Err(state_invalid());
        }
        Step::Transfer { .. } => "bootstrap-writer-transfer",
        Step::WriterPlan { .. } => "bootstrap-writer-plan",
        Step::ApproveWriter { .. } => "bootstrap-writer-approve-configuration",
        Step::ApproveDeployment { .. } => "bootstrap-writer-approve-deployment",
        Step::PreflightWriter(_) => "bootstrap-writer-preflight",
        Step::DeliverWriter(_) => "bootstrap-writer-deliver",
        Step::CapacityRequirements { .. } => "bootstrap-writer-capacity-requirements",
        Step::MeasureImage { .. } => "bootstrap-writer-measure-image",
        Step::MeasureCapacity { .. } => "bootstrap-writer-measure-capacity",
        Step::PublishPending { .. } => "bootstrap-writer-publish-pending",
        Step::RenewPending { .. } => "bootstrap-writer-renew-pending",
        Step::ProbeWriter { .. } => "bootstrap-writer-probe",
        Step::ReaderPlan { .. } => "bootstrap-writer-reader-plan",
    };
    if !audit_event(log, action_event(CLI_ACTOR, operation, action)) {
        return Err(internal("cannot audit the bootstrap-writer request"));
    }
    let outcome = request.execute(d, &input.step, None, connect, open_probe, platform)?;
    let result = match outcome {
        Outcome::Published(report) => json!({
            "stage": "published", "report": report,
            "acknowledgement": TransferAcknowledgement::from(report.as_ref()),
            "next_step": "review the loss report before explicitly acknowledging the transfer",
        }),
        Outcome::Transferred(done) => json!({
            "stage": "transferred", "epoch": done.epoch, "phase_two_id": done.phase_two_id,
            "receipt": done.receipt,
            "next_step": "retain custody pending qualified encrypted writer startup; no writer was deployed",
        }),
        Outcome::Plan(plan) => plan,
        Outcome::ConfigurationApproved => json!({
            "stage":"writer_configuration_approved", "deployable":false,
            "next_step":"retain custody; this review does not qualify capacity or authorize deployment",
        }),
    };
    Ok(json!({"operation_id": operation, "tenant_id": intent.tenant_id, "bootstrap": result}))
}
