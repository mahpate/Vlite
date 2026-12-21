//! Operator-only first writer selection. Never an HTTP transfer route.
use super::*;
use crate::server::{
    backup_policy::{Admitted, Policy},
    cloud_backup::{AuthMode, Sets, Target, azure},
};
use seed::custody::first_writer::{BootstrapStep as Step, Outcome, Probe, Request};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    request_digest: String,
    expected_lifecycle_generation: u64,
    validator: String,
    policy: Policy,
    ack_irreversible: bool,
    step: Step,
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
    execute_over(
        d,
        log,
        operation,
        bytes,
        |target| archive(target, controller),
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
    execute_over(d, log, operation, bytes, connect, || {
        panic!("unexpected ARM probe")
    })
}

pub(super) fn execute_over<'a>(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    bytes: &[u8],
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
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
        Step::Transfer { .. } => "bootstrap-writer-transfer",
        Step::WriterPlan { .. } => "bootstrap-writer-plan",
        Step::ApproveWriter { .. } => "bootstrap-writer-approve-configuration",
        Step::CapacityRequirements { .. } => "bootstrap-writer-capacity-requirements",
        Step::MeasureImage { .. } => "bootstrap-writer-measure-image",
        Step::PublishPending { .. } => "bootstrap-writer-publish-pending",
        Step::RenewPending { .. } => "bootstrap-writer-renew-pending",
        Step::ProbeWriter { .. } => "bootstrap-writer-probe",
        Step::ReaderPlan { .. } => "bootstrap-writer-reader-plan",
    };
    if !audit_event(log, action_event(CLI_ACTOR, operation, action)) {
        return Err(internal("cannot audit the bootstrap-writer request"));
    }
    let outcome = request.execute(d, &input.step, connect, open_probe)?;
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
