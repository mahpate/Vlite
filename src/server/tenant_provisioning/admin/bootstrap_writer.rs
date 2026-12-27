//! Operator-only first writer selection. HTTP review never authorizes transfer.
use super::*;
use crate::server::{
    backup_policy::{Admitted, Policy},
    cloud_backup::{AuthMode, Sets, Target, azure},
};
use seed::custody::first_writer::{
    BootstrapStep as Step, DecisionFile, DecisionKind, LocalCapacity, LocalPending, LocalTransfer,
    Outcome, PairedConfiguration, Platform, Probe, Request,
};
use std::time::{Duration, Instant};

pub(super) mod capacity_watch;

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
            local_publication: None,
            local_pending: None,
            local_capacity: None,
        })
    }
}

pub(super) struct Publication {
    pub(super) review: Review,
    local: Option<LocalApproval>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PublicationDocument {
    schema: String,
    operation_id: String,
    tenant_id: String,
    principal: String,
    request: Input,
    #[serde(default)]
    watch_transfer: bool,
    #[serde(default)]
    watch_configuration: bool,
}

struct LocalApproval {
    file: DecisionFile,
    tenant_id: String,
    principal: String,
    watch_transfer: bool,
    watch_configuration: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConfigurationDocument {
    schema: String,
    operation_id: String,
    tenant_id: String,
    principal: String,
    request_digest: String,
    publication_sha256: String,
    transfer_sha256: String,
    controller_pending: bool,
    #[serde(default)]
    watch_capacity: bool,
    writer_review: Value,
}

impl Publication {
    pub(super) fn new(input: Input) -> Result<Self, &'static str> {
        let (review, Step::Publish {}) = Review::checked(input)? else {
            return Err("the request step must be publish");
        };
        Ok(Self {
            review,
            local: None,
        })
    }

    fn eligible(d: &Deployments, grants: &WriterPublications, op: &str) -> bool {
        grants.watch
            && !grants.approvals.contains_key(op)
            && !d.installer_delivery_approvals.contains_key(op)
            && !d
                .writer_renewals
                .as_ref()
                .is_some_and(|(_, r)| r.contains_key(op))
    }

    fn local(
        d: &Deployments,
        grants: &WriterPublications,
        op: &str,
    ) -> Result<Option<Self>, ApiError> {
        if !Self::eligible(d, grants, op) {
            return Ok(None);
        }
        let kind = DecisionKind::Publication;
        let Some((file, value)) = kind.read(&d.custody()?, op)? else {
            return Ok(None);
        };
        let doc: PublicationDocument = serde_json::from_value(value).map_err(|_| kind.invalid())?;
        let mut publication = Self::new(doc.request).map_err(|_| kind.invalid())?;
        if doc.schema != "vlite.local-writer-publication/1"
            || doc.operation_id != op
            || (doc.watch_configuration && !doc.watch_transfer)
            || publication
                .review
                .managed_writer()
                .is_none_or(|w| w.eq_ignore_ascii_case(&grants.controller))
        {
            return Err(kind.invalid());
        }
        publication.local = Some(LocalApproval {
            file,
            tenant_id: doc.tenant_id,
            principal: doc.principal,
            watch_transfer: doc.watch_transfer,
            watch_configuration: doc.watch_configuration,
        });
        Ok(Some(publication))
    }

    fn pinned(
        d: &Deployments,
        grants: &WriterPublications,
        op: &str,
        digest: &str,
    ) -> Result<Self, ApiError> {
        Self::local(d, grants, op)?
            .filter(|p| {
                p.local
                    .as_ref()
                    .is_some_and(|g| g.watch_transfer && g.file.digest == digest)
            })
            .ok_or_else(|| DecisionKind::Publication.invalid())
    }

    fn request<'a>(&'a self, intent: &'a Intent) -> Result<Request<'a>, ApiError> {
        let mut request = self.review.request(intent)?;
        if let Some(local) = &self.local {
            if local.tenant_id != intent.tenant_id || local.principal != intent.principal {
                return Err(DecisionKind::Publication.invalid());
            }
            request.local_publication = Some(&local.file);
        }
        Ok(request)
    }

    pub(super) fn publish(
        &self,
        d: &Deployments,
        log: Option<&audit::Log>,
        operation: &str,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<(), ApiError> {
        let intent = load(d, operation)?;
        let request = self.request(&intent)?;
        let mut event = action_event(
            "worker:writer-publication",
            operation,
            "bootstrap-writer-publish",
        );
        let audit_failed = || internal("cannot audit the first writer publication");
        if let Some(local) = &self.local {
            event["approval_sha256"] = json!(local.file.digest);
            log.ok_or_else(audit_failed)?
                .append(event, true)
                .map_err(|_| audit_failed())?;
        } else if !audit_event(log, event) {
            return Err(audit_failed());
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

#[derive(Default)]
pub(super) struct PublicationWatch {
    after: String,
    states: BTreeMap<String, Watched>,
}

enum Watched {
    Refused,
    Transfer(TransferWatch),
    Configuration {
        publication_sha256: String,
        refused: bool,
    },
    Capacity(capacity_watch::Watch),
    FirstReader {
        next: Option<Instant>,
        delay: Duration,
    },
    Done,
}

const MAX_READER_RETRY: Duration = Duration::from_secs(60);

impl Watched {
    // A consumed delivery is a scheduling hint, never readiness. On restart
    // resume observation instead of replaying pre-claim writer steps.
    fn after_delivery(d: &Deployments, op: &str) -> Result<Option<Self>, ApiError> {
        if d.dedicated_aca_profiles.contains_key(op)
            && seed::custody::first_writer::delivery_started(&d.ops, op)?
        {
            return Ok(Some(Self::FirstReader {
                next: Some(Instant::now()),
                delay: Duration::from_secs(5),
            }));
        }
        Ok(None)
    }

    fn due(&self, now: Instant) -> bool {
        match self {
            Self::Done => false,
            Self::FirstReader { next, .. } => next.is_some_and(|at| at <= now),
            _ => true,
        }
    }
}

impl PublicationWatch {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn with_capacity(op: &str, watch: capacity_watch::Watch) -> Self {
        Self {
            after: op.to_owned(),
            states: BTreeMap::from([(op.to_owned(), Watched::Capacity(watch))]),
        }
    }

    pub(super) fn tick(&mut self, d: &Deployments, log: Option<&audit::Log>) {
        match d.objects.read() {
            Err(error) => log_stderr(
                "warn",
                "tenant_provisioning",
                json!({"event":"tenant_writer_watch_failed","code":error.code}).to_string(),
            ),
            Ok((snapshot, _)) => {
                if let Err(error) = self.next(d, log, &snapshot) {
                    let mut level = "warn";
                    let event = match self.states.get(&self.after) {
                        Some(Watched::Transfer(_)) => "tenant_writer_transfer_failed",
                        Some(Watched::Configuration { .. }) => "tenant_writer_configuration_failed",
                        Some(Watched::Capacity(watch)) => watch.failure_event(),
                        Some(Watched::FirstReader { delay, .. })
                            if *delay < MAX_READER_RETRY
                                && matches!(
                                    error.code,
                                    "seed_bootstrap_mismatch"
                                        | "pending_writer_busy"
                                        | "pending_writer_transition"
                                        | "projection_stale"
                                        | "readiness_unproven"
                                ) =>
                        {
                            level = "info";
                            "tenant_first_reader_waiting"
                        }
                        Some(Watched::FirstReader { .. }) => "tenant_first_reader_request_failed",
                        _ => "tenant_writer_publication_failed",
                    };
                    let mut failure = json!({
                        "event":event, "operation_id":self.after, "code":error.code
                    });
                    if error.code == "seed_successor_measurement_failed"
                        && error
                            .message
                            .starts_with("maintenance_pin_release_failed: ")
                    {
                        failure["recovery"] = json!(error.message);
                    }
                    log_stderr(level, "tenant_provisioning", failure.to_string());
                }
            }
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn poll(
        &mut self,
        d: &Deployments,
        log: Option<&audit::Log>,
    ) -> Result<(), ApiError> {
        self.next(d, log, &d.objects.read()?.0)
    }

    /// Only reserved Creates are scheduling hints. Never enumerate the admin
    /// directory or use an approval file to choose a control-store key.
    fn next(
        &mut self,
        d: &Deployments,
        log: Option<&audit::Log>,
        snapshot: &Snapshot,
    ) -> Result<(), ApiError> {
        let grants = d.writer_publications.as_ref().ok_or_else(state_invalid)?;
        let candidates: BTreeSet<_> = snapshot
            .pending_candidates()
            .filter(|op| Publication::eligible(d, grants, op))
            .collect();
        self.states.retain(|op, _| candidates.contains(op.as_str()));
        let now = Instant::now();
        let Some(op) = candidates
            .iter()
            .copied()
            .filter(|op| self.states.get(*op).is_none_or(|state| state.due(now)))
            .min_by_key(|op| (*op <= self.after.as_str(), *op))
        else {
            return Ok(());
        };
        op.clone_into(&mut self.after);
        // Delivery may have consumed the one-shot intent and lost the PUT
        // reply. The running watcher must recover just as a restart would.
        if matches!(self.states.get(op), None | Some(Watched::Capacity(_)))
            && let Some(next) = Watched::after_delivery(d, op)?
        {
            self.states.insert(op.to_owned(), next);
        }
        match self.states.get_mut(op) {
            Some(Watched::Transfer(watch)) => {
                if watch.poll(d, log, op, |t| controller_archive(d, t, &grants.controller))? {
                    let next = if watch.watch_configuration {
                        Watched::Configuration {
                            publication_sha256: watch
                                .publication_sha256
                                .take()
                                .ok_or_else(state_invalid)?,
                            refused: false,
                        }
                    } else {
                        Watched::Done
                    };
                    self.states.insert(op.to_owned(), next);
                }
            }
            Some(Watched::Configuration {
                publication_sha256,
                refused,
            }) => {
                if *refused {
                    if DecisionKind::Configuration.absent(&d.custody()?, op)? {
                        *refused = false;
                        log_stderr(
                            "info",
                            "tenant_provisioning",
                            json!({"event":"tenant_writer_configuration_waiting","operation_id":op}).to_string(),
                        );
                    }
                    return Ok(());
                }
                let result = local_configuration(d, grants, log, op, publication_sha256);
                *refused = result.is_err();
                if let Some(next) = result? {
                    log_stderr(
                        "info",
                        "tenant_provisioning",
                        json!({"event":"tenant_writer_configuration_approved","operation_id":op})
                            .to_string(),
                    );
                    self.states.insert(op.to_owned(), next);
                }
            }
            Some(Watched::Capacity(watch)) => {
                if watch.poll(d, grants, log, op)? {
                    let next = Watched::after_delivery(d, op)?.unwrap_or(Watched::Done);
                    self.states.insert(op.to_owned(), next);
                }
            }
            Some(Watched::FirstReader { next, delay }) => {
                if let Err(error) = dedicated::record_reader(d, log, op) {
                    // Leave the seed lock available for Pending renewals during
                    // cold start. A changed binding requires a catalog reload.
                    *next = (error.code != "reader_plan_unbound").then(|| Instant::now() + *delay);
                    *delay = (*delay * 2).min(MAX_READER_RETRY);
                    return Err(error);
                }
                self.states.insert(op.to_owned(), Watched::Done);
            }
            Some(Watched::Refused) => {
                if DecisionKind::Publication.absent(&d.custody()?, op)? {
                    self.states.remove(op);
                    log_stderr(
                        "info",
                        "tenant_provisioning",
                        json!({
                            "event":"tenant_writer_publication_waiting","operation_id":op
                        })
                        .to_string(),
                    );
                }
            }
            Some(Watched::Done) => {}
            None => match Self::publish(d, grants, log, op) {
                Ok(None) => {}
                Ok(Some(state)) => {
                    self.states.insert(op.to_owned(), state);
                }
                Err(error) => {
                    self.states.insert(op.to_owned(), Watched::Refused);
                    return Err(error);
                }
            },
        }
        Ok(())
    }

    fn publish(
        d: &Deployments,
        grants: &WriterPublications,
        log: Option<&audit::Log>,
        op: &str,
    ) -> Result<Option<Watched>, ApiError> {
        let Some(approval) = Publication::local(d, grants, op)? else {
            return Ok(None);
        };
        if !d.ops.delivery(op)?.is_some_and(|r| r.acknowledged) {
            return Ok(None);
        }
        let local = approval.local.as_ref().ok_or_else(state_invalid)?;
        if !seed::custody::first_writer::transfer_started(&d.ops.journal(op)?) {
            approval.publish(d, log, op, |t| controller_archive(d, t, &grants.controller))?;
        }
        Ok(Some(if local.watch_transfer {
            Watched::Transfer(TransferWatch {
                publication_sha256: Some(local.file.digest.clone()),
                watch_configuration: local.watch_configuration,
                refused: false,
            })
        } else {
            Watched::Done
        }))
    }
}

/// A rejected decision must be withdrawn before another attempt. Never
/// re-audit or download the encrypted seed on every tick for a stale file.
#[derive(Default)]
pub(super) struct TransferWatch {
    refused: bool,
    publication_sha256: Option<String>,
    watch_configuration: bool,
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
            if DecisionKind::Transfer.absent(&directory, operation)? {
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
        let result = local_transfer(
            d,
            &directory,
            log,
            operation,
            self.publication_sha256.as_deref(),
            connect,
        );
        self.refused = result.is_err();
        result
    }
}

fn local_transfer(
    d: &Deployments,
    directory: &seed::custody::Directory,
    log: Option<&audit::Log>,
    operation: &str,
    publication_sha256: Option<&str>,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<bool, ApiError> {
    let grants = d.writer_publications.as_ref().ok_or_else(state_invalid)?;
    if publication_sha256.is_none() && !grants.local_transfers.contains(operation) {
        return Err(state_invalid());
    }
    let Some(approval) = LocalTransfer::read(directory, operation)? else {
        return Ok(false);
    };
    let intent = load(d, operation)?;
    approval.check(&intent)?;
    let local;
    let grant = if let Some(digest) = publication_sha256 {
        local = Publication::pinned(d, grants, operation, digest)?;
        &local
    } else {
        grants.approvals.get(operation).ok_or_else(state_invalid)?
    };
    let request = grant.request(&intent)?;
    let mut event = action_event(
        "operator:local-writer-transfer",
        operation,
        "bootstrap-writer-transfer",
    );
    event["approval_sha256"] = json!(approval.file.digest);
    if let Some(digest) = publication_sha256 {
        event["publication_sha256"] = json!(digest);
    }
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

struct Configuration {
    file: DecisionFile,
    doc: ConfigurationDocument,
    grant: Publication,
    transfer: LocalTransfer,
}

impl Configuration {
    fn into_pair(self) -> (Publication, PairedConfiguration) {
        (
            self.grant,
            PairedConfiguration {
                transfer: self.transfer,
                file: self.file,
                review: self.doc.writer_review,
                controller_pending: self.doc.controller_pending,
            },
        )
    }
}

fn read_configuration(
    d: &Deployments,
    grants: &WriterPublications,
    intent: &Intent,
    expected_publication: Option<&str>,
) -> Result<Option<Configuration>, ApiError> {
    let op = &intent.operation_id;
    let directory = d.custody()?;
    let kind = DecisionKind::Configuration;
    let Some((file, value)) = kind.read(&directory, op)? else {
        return Ok(None);
    };
    let doc: ConfigurationDocument = serde_json::from_value(value).map_err(|_| kind.invalid())?;
    if expected_publication.is_some_and(|expected| expected != doc.publication_sha256) {
        return Err(kind.invalid());
    }
    let grant = Publication::pinned(d, grants, op, &doc.publication_sha256)?;
    let transfer =
        LocalTransfer::read(&directory, op)?.ok_or_else(|| DecisionKind::Transfer.invalid())?;
    transfer.check(intent)?;
    if !grant.local.as_ref().is_some_and(|g| g.watch_configuration)
        || doc.schema != "vlite.local-writer-configuration/1"
        || doc.operation_id != *op
        || doc.tenant_id != intent.tenant_id
        || doc.principal != intent.principal
        || doc.request_digest != intent.request_digest
        || doc.transfer_sha256 != transfer.file.digest
    {
        return Err(kind.invalid());
    }
    grant.request(intent)?;
    Ok(Some(Configuration {
        file,
        doc,
        grant,
        transfer,
    }))
}

fn local_configuration(
    d: &Deployments,
    grants: &WriterPublications,
    log: Option<&audit::Log>,
    op: &str,
    publication_sha256: &str,
) -> Result<Option<Watched>, ApiError> {
    if DecisionKind::Configuration.absent(&d.custody()?, op)? {
        return Ok(None);
    }
    let intent = load(d, op)?;
    let Some(configuration) = read_configuration(d, grants, &intent, Some(publication_sha256))?
    else {
        return Ok(None);
    };
    let next = if configuration.doc.watch_capacity {
        Watched::Capacity(capacity_watch::Watch::new(
            configuration.file.digest.clone(),
        ))
    } else {
        Watched::Done
    };
    let (grant, decision) = configuration.into_pair();
    let request = grant.request(&intent)?;
    let mut event = action_event(
        "operator:local-writer-configuration",
        op,
        "bootstrap-writer-approve-configuration",
    );
    event["approval_sha256"] = json!(decision.file.digest);
    event["publication_sha256"] = json!(publication_sha256);
    event["transfer_sha256"] = json!(decision.transfer.file.digest);
    let audit_failed = || internal("cannot audit the local writer configuration");
    log.ok_or_else(audit_failed)?
        .append(event, true)
        .map_err(|_| audit_failed())?;
    match request.execute(
        d,
        &Step::ApproveWriterPaired(decision),
        None,
        |t| controller_archive(d, t, &grants.controller),
        || Err(proof_refused()),
        None,
    )? {
        Outcome::ConfigurationApproved => Ok(Some(next)),
        _ => Err(state_invalid()),
    }
}

/// A renewal can use the reviewed acknowledgement, but cannot transfer.
pub(super) struct Renewal {
    pub(super) review: Review,
    acknowledgement: TransferAcknowledgement,
    local: Option<Box<LocalPending>>,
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
            local: None,
        })
    }

    pub(super) fn watched(d: &Deployments, op: &str) -> bool {
        d.pending_refusals.is_some()
            && d.writer_publications
                .as_ref()
                .is_some_and(|grants| Publication::eligible(d, grants, op))
    }

    pub(super) fn controller<'a>(&self, d: &'a Deployments) -> Result<&'a str, ApiError> {
        if self.local.is_some() {
            d.writer_publications
                .as_ref()
                .map(|p| p.controller.as_str())
        } else {
            d.writer_renewals.as_ref().map(|(id, _)| id.as_str())
        }
        .ok_or_else(state_invalid)
    }

    fn request<'a>(&'a self, intent: &'a Intent) -> Result<Request<'a>, ApiError> {
        let mut request = self.review.request(intent)?;
        request.local_pending = self.local.as_deref();
        Ok(request)
    }

    // A stale observation fails this pass, not the operator's decision.
    // The next pass must still reopen every file and pin a matching predecessor.
    pub(super) fn decision_refused(error: &ApiError) -> bool {
        error.status.is_client_error()
            && !matches!(
                error.code,
                "projection_source_changed"
                    | "projection_conflict"
                    | "reader_enrollment_stale"
                    | "readiness_unproven"
            )
    }

    pub(super) fn refuse(d: &Deployments, op: &str) -> Result<(), ApiError> {
        d.pending_refusals
            .as_ref()
            .ok_or_else(state_invalid)?
            .lock()
            .map_err(crate::server::internal)?
            .insert(op.to_owned());
        Ok(())
    }

    // Only a scheduling check. Never load or retain a grant on the poller.
    pub(super) fn waiting(d: &Deployments, op: &str) -> Result<bool, ApiError> {
        let refused = d.pending_refusals.as_ref().ok_or_else(state_invalid)?;
        if DecisionKind::Pending.absent(&d.custody()?, op)? {
            refused.lock().map_err(crate::server::internal)?.remove(op);
            return Ok(true);
        }
        Ok(refused
            .lock()
            .map_err(crate::server::internal)?
            .contains(op))
    }

    pub(super) fn poll(d: &Deployments, op: &str) -> Result<Option<Self>, ApiError> {
        if Self::waiting(d, op)? {
            return Ok(None);
        }
        let result = Self::local(d, op);
        if result
            .as_ref()
            .is_err_and(|error| error.status.is_client_error())
        {
            Self::refuse(d, op)?;
        }
        result
    }

    // Reopen the complete chain for each use, including read-only probes.
    // The new decision pins the configuration, which pins both predecessors.
    fn local(d: &Deployments, op: &str) -> Result<Option<Self>, ApiError> {
        if !Self::watched(d, op) {
            return Ok(None);
        }
        let refused = d.pending_refusals.as_ref().ok_or_else(state_invalid)?;
        if refused
            .lock()
            .map_err(crate::server::internal)?
            .contains(op)
        {
            return Ok(None);
        }
        let kind = DecisionKind::Pending;
        let Some((file, value)) = kind.read(&d.custody()?, op)? else {
            return Ok(None);
        };
        let grants = d.writer_publications.as_ref().ok_or_else(state_invalid)?;
        let intent = load(d, op)?;
        let config = read_configuration(d, grants, &intent, None)?.ok_or_else(|| kind.invalid())?;
        let sha = value["approval_sha256"]
            .as_str()
            .ok_or_else(|| kind.invalid())?;
        let version = value["approval_version"]
            .as_str()
            .ok_or_else(|| kind.invalid())?;
        if !config.doc.controller_pending
            || !is_hex(sha, 64)
            || version.trim().is_empty()
            || value
                != json!({
                    "schema":"vlite.local-writer-pending/1",
                    "operation_id":op, "tenant_id":intent.tenant_id, "principal":intent.principal,
                    "request_digest":intent.request_digest, "configuration_sha256":config.file.digest,
                    "approval_sha256":sha, "approval_version":version,
                    "initialize_once":true, "renew_pending":true
                })
        {
            return Err(kind.invalid());
        }
        Ok(Some(Self {
            review: config.grant.review,
            acknowledgement: config.transfer.acknowledgement,
            local: Some(Box::new(LocalPending {
                publication: config.grant.local.ok_or_else(state_invalid)?.file,
                transfer: config.transfer.file,
                configuration: config.file,
                decision: file,
                review: config.doc.writer_review,
                approval_sha256: sha.to_owned(),
                approval_version: version.to_owned(),
            })),
        }))
    }
}

const RENEWAL_ACTOR: &str = "worker:writer-renewal";

/// A separate startup or local grant may spend one initialization attempt. Even a
/// lost response leaves only ordinary, predecessor-bound renewal on restart.
pub(super) fn refresh(
    d: &Deployments,
    log: Option<&audit::Log>,
    operation: &str,
    renewal: &Renewal,
    connect: impl Fn(&Target) -> Result<Sets, ApiError>,
) -> Result<(), ApiError> {
    let digest = renewal
        .local
        .as_ref()
        .map(|local| &local.approval_sha256)
        .or_else(|| d.writer_initializations.get(operation));
    if let Some(digest) = digest
        && seed::custody::first_writer::initialization_unused(&d.ops, operation)?
    {
        let intent = load(d, operation)?;
        let request = renewal.request(&intent)?;
        if !audit_renewal(
            log,
            renewal,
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

fn audit_renewal(log: Option<&audit::Log>, renewal: &Renewal, mut event: Value) -> bool {
    if let Some(local) = &renewal.local {
        event["decision_sha256"] = json!(local.decision.digest);
        event["approval_sha256"] = json!(local.approval_sha256);
        return log.is_some_and(|log| log.append(event, true).is_ok());
    }
    audit_event(log, event)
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
    let request = renewal.request(&intent)?;
    if !audit_renewal(
        log,
        renewal,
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
type ArchiveConnector = dyn Fn(&Target) -> Result<Sets, ApiError> + Send + Sync;

#[cfg(all(test, target_os = "linux"))]
pub(super) struct Loopback {
    pub(super) connect: Box<ArchiveConnector>,
    pub(super) probe: Box<dyn Fn() -> Probe<'static> + Send + Sync>,
    pub(super) usages: Box<dyn Fn() -> Box<dyn aca::preflight_evidence::Usages> + Send + Sync>,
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

pub(super) fn publication_review(
    d: &Deployments,
    intent: &Intent,
    actor: &str,
    review: StatusReview,
) -> Result<Value, ApiError> {
    let unbound = || match review {
        StatusReview::Seed => conflict(
            "seed_review_unbound",
            "review requires the original administrator and a matching writer publication approval",
        ),
        StatusReview::Writer => conflict(
            "writer_review_unbound",
            "review requires the original administrator, publication approval and local transfer decision",
        ),
        StatusReview::Capacity => conflict(
            "capacity_review_unbound",
            "sizing requires the original administrator and retained local writer configuration decisions",
        ),
        StatusReview::Compute => conflict(
            "compute_review_unbound",
            "compute review requires the original administrator and retained local writer configuration decisions",
        ),
    };
    let op = &intent.operation_id;
    let grants = d.writer_publications.as_ref().ok_or_else(unbound)?;
    if intent.principal != actor {
        return Err(unbound());
    }
    let (local, configuration) = if matches!(review, StatusReview::Capacity | StatusReview::Compute)
    {
        let (grant, decision) = read_configuration(d, grants, intent, None)
            .map_err(|_| unbound())?
            .ok_or_else(unbound)?
            .into_pair();
        (Some(grant), Some(decision))
    } else {
        (
            Publication::local(d, grants, op).map_err(|_| unbound())?,
            None,
        )
    };
    let grant = grants
        .approvals
        .get(op)
        .or(local.as_ref())
        .filter(|g| intent.request_digest == g.review.request_digest)
        .ok_or_else(unbound)?;
    let request = grant.request(intent).map_err(|_| unbound())?;
    let step = match review {
        StatusReview::Seed => Step::ReviewPaired,
        StatusReview::Capacity | StatusReview::Compute => Step::ReviewSizingPaired {
            decision: configuration.ok_or_else(unbound)?,
            compute: matches!(review, StatusReview::Compute),
        },
        StatusReview::Writer => {
            if !grants.local_transfers.contains(op)
                && !grant.local.as_ref().is_some_and(|g| g.watch_transfer)
            {
                return Err(unbound());
            }
            let decision = LocalTransfer::read(&d.custody()?, op)
                .map_err(|_| unbound())?
                .ok_or_else(unbound)?;
            decision.check(intent).map_err(|_| unbound())?;
            Step::ReviewWriterPaired(decision)
        }
    };
    let source = if matches!(review, StatusReview::Compute) {
        let (dir, _) = d.locked_admin.as_ref().ok_or_else(unbound)?;
        Some(compute_source(d, dir, &grants.controller))
    } else {
        None
    };
    let result = request
        .execute(
            d,
            &step,
            None,
            |target| controller_archive(d, target, &grants.controller),
            || Err(proof_refused()),
            source.as_ref().map(Platform::Preflight),
        )
        .map_err(|error| {
            // Only fixed quota messages (including the required ARM action)
            // can pass through; do not expose custody or provider details.
            if matches!(review, StatusReview::Compute) && error.code == "quota_unproven" {
                return error;
            }
            ApiError::new(
                error.status,
                error.code,
                match review {
                    StatusReview::Seed => "could not verify the settled first writer publication",
                    StatusReview::Writer => "could not verify the transferred writer configuration",
                    StatusReview::Capacity => {
                        "could not verify the approved writer storage requirements"
                    }
                    StatusReview::Compute => "could not verify the approved writer compute budget",
                },
            )
        })?;
    match result {
        Outcome::Plan(review) => Ok(review),
        _ => Err(state_invalid()),
    }
}

fn compute_source(
    _d: &Deployments,
    dir: &std::path::Path,
    controller: &str,
) -> aca::preflight_evidence::Source {
    use aca::preflight_evidence::Source;
    #[cfg(all(test, target_os = "linux"))]
    if let Some(local) = _d.loopback.get() {
        return Source::for_test(dir.join(aca::preflight_evidence::RECORD), (local.usages)());
    }
    Source::production(dir, Some(controller.to_owned()))
}

pub(super) fn reader_plan(
    d: &Deployments,
    operation: &str,
    actor: &str,
    reader: reader_inputs::FirstReader,
) -> Result<Value, ApiError> {
    verified_reader_plan(d, operation, actor, reader, false)
}

pub(super) fn verified_reader_plan(
    d: &Deployments,
    operation: &str,
    actor: &str,
    reader: reader_inputs::FirstReader,
    require_pending: bool,
) -> Result<Value, ApiError> {
    let unbound = || {
        conflict(
            "reader_plan_unbound",
            "planning requires the original administrator and a matching writer renewal",
        )
    };
    let local = Renewal::local(d, operation).map_err(|error| {
        if error.status.is_server_error() {
            ApiError::new(
                error.status,
                error.code,
                "could not verify the first reader plan",
            )
        } else {
            unbound()
        }
    })?;
    let renewal = d
        .writer_renewals
        .as_ref()
        .and_then(|(_, grants)| grants.get(operation))
        .or(local.as_ref())
        .ok_or_else(unbound)?;
    let controller = renewal.controller(d)?;
    let intent = load(d, operation)?;
    if intent.principal != actor
        || renewal.review.request_digest != intent.request_digest
        || dedicated::binding(&intent.payload).is_some_and(|bound| !bound.matches(actor, &reader))
    {
        return Err(unbound());
    }
    if reader.identity.client_id.eq_ignore_ascii_case(controller) {
        return Err(invalid("the reader cannot use the controller identity"));
    }
    let step = Step::ReaderPlan {
        acknowledgement: renewal.acknowledgement.clone(),
        reader,
        require_pending,
    };
    let result = renewal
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

pub(super) fn approve_readers(
    d: &Deployments,
    operation: &str,
    actor: &str,
    input: ReaderApproval,
) -> Result<(Value, bool), ApiError> {
    let mismatch = || {
        conflict(
            "reader_approval_mismatch",
            "approval requires the original administrator's exact submitted first reader plan and writer projection",
        )
    };
    // Require the intent before planning: FirstReader::plan checks both
    // retained documents byte-for-byte when the operation already exists.
    let id = &input.reader_operation_id;
    let accepted = load(d, id)?;
    if accepted.principal != actor
        || accepted.tenant_id != input.approval_draft.approval.tenant_id
        || !matches!(
            accepted.payload,
            Payload::SetReaders {
                fleet: Fleet::Present { .. },
                ..
            }
        )
    {
        return Err(mismatch());
    }
    let create = load(d, operation)?;
    if let Some(bound) = dedicated::binding(&create.payload)
        && (bound.operation_id != *id || !bound.recorded(&d.ops, &create)?)
    {
        return Err(mismatch());
    }
    let verified = verified_reader_plan(d, operation, actor, input.reader, true)?;
    let plan = &verified["reader_plan"];
    let draft: archive_target::ApprovalRequest =
        serde_json::from_value(plan["approval_draft"].clone()).map_err(internal)?;
    if plan["reader_operation_id"] != *id
        || plan["expected_writer_projection"]["projection_sha256"] != input.writer_projection_sha256
        || draft != input.approval_draft
        || d.ops.read_intent(id)?.as_ref() != Some(&accepted)
    {
        return Err(mismatch());
    }
    let journal = d.ops.journal(id)?;
    let (snapshot, _) = d.objects.read()?;
    if journal.closed
        || journal.attempt.is_some()
        || snapshot.withdrawn(&accepted.tenant_id, id)
        || d.ops.terminal(id)?.is_some()
    {
        return Err(conflict(
            "operation_not_provisionable",
            "only a waiting first reader request can be approved",
        ));
    }
    let (mut view, new) = archive_target::approve_readers(&d.ops, &draft)?;
    view["reader_operation_id"] = json!(id);
    Ok((view, new))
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
    let local = Renewal::local(d, operation).map_err(|_| unbound())?;
    let renewal = d
        .writer_renewals
        .as_ref()
        .and_then(|(_, grants)| grants.get(operation))
        .or(local.as_ref())
        .filter(|r| r.review.validator == input.validator)
        .ok_or_else(unbound)?;
    let controller = renewal.controller(d)?;
    let intent = load(d, operation)?;
    let request = renewal.request(&intent)?;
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
        local_publication: None,
        local_pending: None,
        local_capacity: None,
    };
    let action = match &input.step {
        Step::Publish {} => "bootstrap-writer-publish",
        Step::PublishPaired
        | Step::ReviewPaired
        | Step::ReviewWriterPaired(_)
        | Step::ApproveWriterPaired(_)
        | Step::ReviewSizingPaired { .. }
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
