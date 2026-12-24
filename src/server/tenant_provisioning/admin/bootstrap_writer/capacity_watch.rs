//! Measurement and v1 review never authorize a launch. A v2 decision
//! additionally requires the separate, live Pending grant.
use super::*;
use crate::server::writer_authority::image::capacity::PENDING_PROFILE;
use seed::custody::first_writer::ReviewedWriter;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    schema: String,
    operation_id: String,
    configuration_sha256: String,
    approval_version: String,
    step: Step,
}

pub(in crate::server::tenant_provisioning::admin) struct Watch {
    configuration_sha256: String,
    measured_sha256: Option<String>,
    reviewed_v1: Option<String>,
    launching: bool,
    refused: bool,
}

impl Watch {
    pub(in crate::server::tenant_provisioning::admin) fn new(configuration_sha256: String) -> Self {
        Self {
            configuration_sha256,
            measured_sha256: None,
            reviewed_v1: None,
            launching: false,
            refused: false,
        }
    }

    pub(super) fn failure_event(&self) -> &'static str {
        if self.launching {
            "tenant_writer_delivery_failed"
        } else if self.measured_sha256.is_some() {
            "tenant_writer_deployment_review_failed"
        } else {
            "tenant_writer_capacity_failed"
        }
    }

    pub(super) fn poll(
        &mut self,
        d: &Deployments,
        grants: &WriterPublications,
        log: Option<&audit::Log>,
        op: &str,
    ) -> Result<bool, ApiError> {
        let (admin_dir, _) = d.locked_admin.as_ref().ok_or_else(state_invalid)?;
        self.poll_over(
            d,
            log,
            op,
            worker::Environment {
                admin_dir,
                controller: &grants.controller,
                #[cfg(test)]
                simulated: None,
            },
            |t| controller_archive(d, t, &grants.controller),
        )
    }

    pub(in crate::server::tenant_provisioning::admin) fn poll_over(
        &mut self,
        d: &Deployments,
        log: Option<&audit::Log>,
        op: &str,
        environment: worker::Environment<'_>,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<bool, ApiError> {
        let kind = if self.measured_sha256.is_some() {
            DecisionKind::Deployment
        } else {
            DecisionKind::Capacity
        };
        let directory = d.custody()?;
        if kind.absent(&directory, op)? {
            if self.refused {
                self.refused = false;
                let event = if self.measured_sha256.is_some() {
                    "tenant_writer_deployment_review_waiting"
                } else {
                    "tenant_writer_capacity_waiting"
                };
                log_stderr(
                    "info",
                    "tenant_provisioning",
                    json!({
                        "event":event, "operation_id":op,
                    })
                    .to_string(),
                );
            }
            return Ok(false);
        }
        if self.refused {
            return Ok(false);
        }
        self.launching = false;
        let result = self.advance(d, log, op, &directory, environment, connect);
        self.refused = result.is_err();
        result
    }

    fn advance(
        &mut self,
        d: &Deployments,
        log: Option<&audit::Log>,
        op: &str,
        directory: &seed::custody::Directory,
        environment: worker::Environment<'_>,
        connect: impl Fn(&Target) -> Result<Sets, ApiError>,
    ) -> Result<bool, ApiError> {
        let grants = d.writer_publications.as_ref().ok_or_else(state_invalid)?;
        // A later v2 decision may opt in without restarting the controller.
        // Don't re-audit or access Blob for an unchanged review-only decision.
        let decision = if self.measured_sha256.is_some() {
            let Some(decision) = DecisionKind::Deployment.read(directory, op)? else {
                return Ok(false);
            };
            if self.reviewed_v1.as_ref() == Some(&decision.0.digest) {
                return Ok(false);
            }
            Some(decision)
        } else {
            None
        };
        let invalid = || DecisionKind::Capacity.invalid();
        let (capacity, value) = DecisionKind::Capacity
            .read(directory, op)?
            .ok_or_else(invalid)?;
        let doc: Document = serde_json::from_value(value).map_err(|_| invalid())?;
        let Step::MeasureCapacity {
            acknowledgement,
            approval_sha256,
            record,
            record_sha256,
            binary_sha256,
            work_dir,
            ..
        } = &doc.step
        else {
            return Err(invalid());
        };
        let work_dir = work_dir.clone();
        let intent = load(d, op)?;
        let config = read_configuration(d, grants, &intent, None)?.ok_or_else(invalid)?;
        if !config.doc.watch_capacity
            || config.file.digest != self.configuration_sha256
            || doc.schema != "vlite.local-writer-capacity/1"
            || doc.operation_id != op
            || doc.configuration_sha256 != config.file.digest
            || doc.approval_version.trim().is_empty()
            || acknowledgement != &config.transfer.acknowledgement
            || !is_hex(approval_sha256, 64)
            || !is_hex(binary_sha256, 64)
            || *record_sha256 != sha256_hex(record.as_bytes())
        {
            return Err(invalid());
        }
        let (grant, configuration) = config.into_pair();
        let mut local = LocalCapacity {
            configuration,
            capacity,
            approval_sha256: approval_sha256.clone(),
            approval_version: doc.approval_version,
            review_files: None,
        };
        let mut request = grant.request(&intent)?;
        let reviewing = self.measured_sha256.is_some();
        let mut event = if reviewing {
            action_event(
                "operator:local-writer-deployment",
                op,
                "bootstrap-writer-approve-deployment",
            )
        } else {
            action_event(
                "operator:local-writer-capacity",
                op,
                "bootstrap-writer-measure-capacity",
            )
        };
        event["capacity_sha256"] = json!(local.capacity.digest);
        event["configuration_sha256"] = json!(local.configuration.file.digest);
        event["approval_sha256"] = json!(local.approval_sha256);
        let mut launch = false;
        let mut step =
            if let Some((measured, report)) = DecisionKind::Measured.read(directory, op)? {
                let unverified = || DecisionKind::Measured.invalid();
                let (trial, digest) = DecisionKind::Trial
                    .read(directory, op)?
                    .ok_or_else(unverified)?;
                let result = &report["bootstrap"];
                let draft = &result["deployment_draft"];
                if digest != measured.digest
                    || report["schema"] != "vlite.local-writer-measured/1"
                    || report["operation_id"] != op
                    || report["tenant_id"] != intent.tenant_id
                    || report["capacity_sha256"] != local.capacity.digest
                    || result["stage"] != "capacity_measured"
                    || result["qualified"] != false
                    || result["deployable"] != false
                    || draft["configuration_sha256"] != *approval_sha256
                    || draft["binary_sha256"] != *binary_sha256
                    || draft["record_sha256"] != *record_sha256
                {
                    return Err(unverified());
                }
                let Some(expected) = &self.measured_sha256 else {
                    // On restart, never re-pin or replace an existing measurement.
                    self.measured_sha256 = Some(measured.digest);
                    return Ok(false);
                };
                let refused = || DecisionKind::Deployment.invalid();
                let (decision, value) = decision.ok_or_else(refused)?;
                let mut required = json!({
                    "schema":"vlite.local-writer-deployment/1", "operation_id":op,
                    "capacity_sha256":local.capacity.digest, "measured_sha256":expected,
                    "approval":draft,
                });
                launch = value["schema"] == "vlite.local-writer-deployment/2";
                if launch {
                    required["schema"] = json!("vlite.local-writer-deployment/2");
                    required["launch"] = json!(PENDING_PROFILE);
                    if !Renewal::watched(d, op) || !local.configuration.controller_pending {
                        return Err(refused());
                    }
                }
                if measured.digest != *expected || value != required {
                    return Err(refused());
                }
                event["measured_sha256"] = json!(expected);
                event["decision_sha256"] = json!(decision.digest);
                local.review_files = Some([trial, measured, decision]);
                Step::ApproveDeployment {
                    acknowledgement: acknowledgement.clone(),
                    record: record.clone(),
                    measurement_line: result["exercise"]["capacity_trial"]["measurement_line"]
                        .as_str()
                        .ok_or_else(unverified)?
                        .to_owned(),
                    approval: serde_json::from_value(draft.clone()).map_err(|_| unverified())?,
                }
            } else {
                if reviewing || !DecisionKind::Trial.absent(directory, op)? {
                    return Err(DecisionKind::Measured.invalid());
                }
                doc.step
            };
        let renewal;
        let mut version = None;
        if launch && let Some((input, etag)) = ReviewedWriter::pending(&d.ops, &intent, &step)? {
            self.launching = true;
            if seed::custody::first_writer::initialization_unused(&d.ops, op)? {
                return Ok(false);
            }
            renewal = Renewal::local(d, op)?.ok_or_else(|| DecisionKind::Pending.invalid())?;
            let pending = renewal.local.as_deref().ok_or_else(state_invalid)?;
            if pending.configuration.digest != self.configuration_sha256 {
                return Err(DecisionKind::Pending.invalid());
            }
            request.local_pending = Some(pending);
            version = Some(etag);
            event["action"] = json!("bootstrap-writer-deliver");
            event["pending_sha256"] = json!(pending.decision.digest);
            step = Step::DeliverWriter(input);
        }
        let failed = || internal("cannot audit the local writer capacity decision");
        log.ok_or_else(failed)?
            .append(event, true)
            .map_err(|_| failed())?;
        request.local_capacity = Some(&local);
        let execute = |platform: Option<Platform<'_>>| {
            request.execute(d, &step, None, connect, || Err(proof_refused()), platform)
        };
        let outcome = match version {
            Some(ref version) => environment.with_isolation(op, |prepared| {
                execute(Some(Platform::Pending {
                    prepared,
                    review_version: version,
                    work_dir: &work_dir,
                }))
            })?,
            None => execute(None)?,
        };
        let Outcome::Plan(plan) = outcome else {
            return Err(state_invalid());
        };
        let event = if matches!(step, Step::DeliverWriter(_)) {
            match plan["stage"].as_str() {
                Some("writer_dispatched") => "tenant_writer_dispatched",
                Some("writer_names_present") => "tenant_writer_names_present",
                _ => return Err(state_invalid()),
            }
        } else if reviewing {
            if plan["stage"] != "deployment_reviewed" {
                return Err(state_invalid());
            }
            if !launch && local.configuration.controller_pending && Renewal::watched(d, op) {
                let [_, _, decision] = local.review_files.as_ref().ok_or_else(state_invalid)?;
                self.reviewed_v1 = Some(decision.digest.clone());
            }
            "tenant_writer_deployment_reviewed"
        } else {
            let (file, saved) = DecisionKind::Measured
                .read(directory, op)?
                .ok_or_else(|| DecisionKind::Measured.invalid())?;
            if plan["stage"] != "capacity_measured" || saved["bootstrap"] != plan {
                return Err(DecisionKind::Measured.invalid());
            }
            self.measured_sha256 = Some(file.digest);
            "tenant_writer_capacity_measured"
        };
        log_stderr(
            "info",
            "tenant_provisioning",
            json!({
                "event":event, "operation_id":op, "measured_sha256":self.measured_sha256,
            })
            .to_string(),
        );
        Ok(matches!(step, Step::DeliverWriter(_))
            || (reviewing && !launch && self.reviewed_v1.is_none()))
    }
}
