//! Conditional operator review, separate from both the five-file
//! configuration approval and the platform's independent admission.
use super::*;
use aca::preflight_evidence::{SuccessorRecord, Usages};

pub(super) const REVIEW: &str = "successor-deployment-approval.json";

pub(super) fn compute_peak(
    ops: &Operations,
    source: &aca::preflight_evidence::Source,
    launch: &delivery::Compute<'_>,
    recheck: impl Fn() -> Result<(), ApiError>,
) -> Result<Value, ApiError> {
    let check = || {
        recheck()?;
        if ops
            .get(&ops.name(launch.operation, delivery::SUCCESSOR_INTENT))?
            .is_some()
        {
            return Err(changed());
        }
        Ok(())
    };
    check()?;
    let peak = source.check_successor(launch, check)?;
    Ok(json!({"apps":peak.apps,"cores_milli":peak.cores_milli,"memory_mib":peak.memory_mib}))
}

pub(super) fn unqualified() -> ApiError {
    conflict(
        "encrypted_capacity_unqualified",
        "operator review cannot replace independent encrypted capacity and platform admission",
    )
}

/// Authorizes only a Pending launch. The bound transport checks live
/// isolation; the writer independently checks its own volume before claim.
pub(in crate::server::tenant_provisioning) struct Admission<'a> {
    digest: &'a str,
    version: &'a str,
    environment: worker::Environment<'a>,
    pending: Option<(&'a Directory, &'a Path, &'a CapacityFile)>,
    /// Test-only: a recorder serving in place of the bound transport.
    #[cfg(all(test, target_os = "linux"))]
    recorded: Option<(&'a dyn delivery::Transport, &'a dyn Usages)>,
}

#[cfg(all(test, target_os = "linux"))]
impl<'a> Admission<'a> {
    /// The recorder `transport` serves; nothing is bound.
    pub(in crate::server::tenant_provisioning) fn rehearsal(
        transport: &'a dyn delivery::Transport,
        usages: &'a dyn Usages,
        admin_dir: &'a std::path::Path,
        digest: &'a str,
        version: &'a str,
    ) -> Self {
        Self {
            digest,
            version,
            environment: worker::Environment {
                admin_dir,
                controller: "",
                simulated: None,
            },
            pending: None,
            recorded: Some((transport, usages)),
        }
    }
}

impl<'a> Admission<'a> {
    pub(super) fn pending(
        environment: worker::Environment<'a>,
        digest: &'a str,
        version: &'a str,
        custody: &'a Directory,
        work_dir: &'a Path,
        capacity: &'a CapacityFile,
    ) -> Self {
        Self {
            digest,
            version,
            environment,
            pending: Some((custody, work_dir, capacity)),
            #[cfg(all(test, target_os = "linux"))]
            recorded: None,
        }
    }

    /// Serves `writer`'s own sealed transport to `deliver`.
    fn deliver<T>(
        &self,
        writer: &delivery::Successor<'_>,
        deliver: impl FnOnce(
            &dyn delivery::Transport,
            &SuccessorRecord<'_>,
            &dyn Usages,
        ) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        #[cfg(all(test, target_os = "linux"))]
        if let Some((transport, usages)) = self.recorded {
            let source =
                aca::preflight_evidence::Source::production(self.environment.admin_dir, None);
            return deliver(transport, &source.successor_record()?, usages);
        }
        worker::successor_delivery(&self.environment, writer, deliver)
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Reviewed {
    pub(super) approval: Approval,
    digest: String,
    version: String,
}

impl Reviewed {
    pub(super) fn load(ops: &Operations, intent: &Intent) -> Result<Self, ApiError> {
        let (bytes, version) = ops
            .get(&ops.name(&intent.operation_id, REVIEW))?
            .ok_or_else(|| {
                conflict(
                    "successor_deployment_missing",
                    "the original deployment review is required",
                )
            })?;
        let mut stored: Value = serde_json::from_slice(&bytes).map_err(|_| changed())?;
        let approval: Approval =
            serde_json::from_value(stored.get_mut("approval").ok_or_else(changed)?.take())
                .map_err(|_| changed())?;
        if version.trim().is_empty() || approval.bytes(intent)? != bytes {
            return Err(changed());
        }
        Ok(Self {
            approval,
            digest: sha256_hex(&bytes),
            version,
        })
    }

    pub(super) fn check(&self, ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
        if Self::load(ops, intent)? != *self {
            return Err(changed());
        }
        Ok(())
    }

    fn intent(&self, intent: &Intent) -> Result<Vec<u8>, ApiError> {
        serde_json::to_vec(&json!({
            "schema":"vlite.seed-successor-delivery/1",
            "operation_id":intent.operation_id, "request_digest":intent.request_digest,
            "tenant_id":intent.tenant_id, "app_resource_id":self.approval.app_resource_id,
            "deployment_approval_sha256":self.digest, "deployment_approval_version":self.version,
            "projection_sha256":self.approval.projection_sha256,
        }))
        .map_err(internal)
    }

    pub(super) fn confirm_claim(
        &self,
        ops: &Operations,
        intent: &Intent,
        configuration: &(Vec<u8>, String),
        plan: &Value,
        file: &CapacityFile,
        projection: &Value,
    ) -> Result<(), ApiError> {
        let draft = Approval::draft(
            intent,
            configuration,
            plan,
            &self.approval.record_sha256,
            file,
            projection,
        )?;
        if draft != self.approval {
            return Err(changed());
        }
        self.delivery_binding(ops, intent)?;
        self.check(ops, intent)
    }

    pub(super) fn delivery_binding(
        &self,
        ops: &Operations,
        intent: &Intent,
    ) -> Result<(String, String), ApiError> {
        let name = ops.name(&intent.operation_id, delivery::SUCCESSOR_INTENT);
        let (saved, version) = ops.get(&name)?.ok_or_else(changed)?;
        if saved != self.intent(intent)? || version.trim().is_empty() {
            return Err(changed());
        }
        Ok((sha256_hex(&saved), version))
    }

    pub(super) fn preflight(
        &self,
        ops: &Operations,
        expected: &str,
        source: &aca::preflight_evidence::Source,
        writer: &delivery::Successor<'_>,
        recheck: impl Fn() -> Result<(), ApiError>,
    ) -> Result<Value, ApiError> {
        let intent = &writer.loaded.intent;
        if expected != self.digest || self.approval.app_resource_id != writer.writer() {
            return Err(changed());
        }
        let peak = compute_peak(ops, source, &writer.compute(), || {
            recheck()?;
            self.check(ops, intent)
        })?;
        Ok(json!({
            "stage":"writer_preflight_checked", "qualified":false, "deployable":false,
            "deployment_approval_sha256":self.digest,
            "peak":peak,
            "next_step":"retain custody; environment quota and budget do not prove encrypted storage capacity or platform admission",
        }))
    }

    pub(super) fn dispatch(
        &self,
        ops: &Operations,
        expected: &str,
        admission: Option<Admission<'_>>,
        writer: delivery::Successor<'_>,
        publisher: impl FnOnce() -> Result<projection::Publisher, ApiError>,
        recheck: impl Fn() -> Result<(), ApiError>,
    ) -> Result<Value, ApiError> {
        if expected != self.digest {
            return Err(changed());
        }
        let admitted = admission.ok_or_else(unqualified)?;
        if admitted.digest != self.digest || admitted.version != self.version {
            return Err(changed());
        }
        let intent = &writer.loaded.intent;
        let publisher = publisher()?;
        let source = publisher.source();
        let (snapshot, version) = source.read()?;
        let pending = writer.pending;
        let inspect = || publisher.observe_pending(&intent.tenant_id, pending, &snapshot, unix_ms);
        let (_, witness) = inspect()?;
        let check = || {
            recheck()?;
            self.check(ops, intent)?;
            if version.trim().is_empty() || source.read()?.1 != version {
                return Err(proof_refused());
            }
            let (window, current) = inspect()?;
            if current != witness {
                return Err(proof_refused());
            }
            Ok(window)
        };
        check()?;
        let record = self.intent(intent)?;
        let delivered = admitted.deliver(&writer, |arm, evidence, usages| {
            let before_create = || {
                #[cfg(all(test, target_os = "linux"))]
                if admitted.recorded.is_some() {
                    return Ok(());
                }
                let (custody, path, file) = admitted.pending.ok_or_else(unqualified)?;
                evidence.check_pending_image(&self.approval.image, &self.approval.binary_sha256)?;
                local_transfer::Trial::check_work(custody, path)?;
                file.check_pending_storage(path).map_err(|_| unqualified())
            };
            writer.deliver(ops, arm, &record, (evidence, usages), before_create, check)
        })?;
        let stage = match delivered {
            delivery::Delivery::Dispatched => "writer_dispatched",
            delivery::Delivery::NamesPresent => "writer_names_present",
        };
        Ok(json!({"stage":stage,"activated":false,"deployable":false,
            "deployment_approval_sha256":self.digest}))
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct Approval {
    app_resource_id: String,
    image: String,
    configuration_sha256: String,
    record_sha256: String,
    measurement_sha256: String,
    binary_sha256: String,
    capacity_file_sha256: String,
    projection_sha256: String,
    binding_sha256: String,
}

pub(super) fn changed() -> ApiError {
    conflict(
        "successor_deployment_mismatch",
        "the reviewed transfer, configuration, capacity inputs and writer projection must match",
    )
}

impl Approval {
    pub(super) fn draft(
        intent: &Intent,
        configuration: &(Vec<u8>, String),
        plan: &Value,
        record_sha256: &str,
        capacity: &CapacityFile,
        projection: &Value,
    ) -> Result<Self, ApiError> {
        let configuration_sha256 = sha256_hex(&configuration.0);
        let binding_sha256 = digest(&(
            "vlite.seed-successor-deployment/1",
            &intent.operation_id,
            &intent.request_digest,
            &intent.tenant_id,
            &configuration_sha256,
            &configuration.1,
            record_sha256,
            &capacity.file_sha256,
            projection,
        ))?;
        Ok(Self {
            app_resource_id: plan["app_resource_id"].as_str().ok_or_else(changed)?.into(),
            image: plan["body"]["properties"]["template"]["containers"][0]["image"]
                .as_str()
                .ok_or_else(changed)?
                .into(),
            configuration_sha256,
            record_sha256: record_sha256.into(),
            measurement_sha256: capacity.measurement_sha256.clone(),
            binary_sha256: capacity.platform.binary_sha256.clone(),
            capacity_file_sha256: capacity.file_sha256.clone(),
            projection_sha256: projection["projection_sha256"]
                .as_str()
                .ok_or_else(changed)?
                .into(),
            binding_sha256,
        })
    }

    pub(super) fn reproduce(
        &self,
        record: &str,
        line: &str,
        restore: RestorePlan,
        growth: u64,
        allowance: u64,
    ) -> Result<CapacityFile, ApiError> {
        let file = crate::server::writer_authority::CapacityTrial {
            record,
            record_sha256: &self.record_sha256,
            binary_sha256: &self.binary_sha256,
            growth,
            allowance,
        }
        .reproduce(restore, line)
        .map_err(|_| changed())?;
        if file.file_sha256 != self.capacity_file_sha256
            || file.measurement_sha256 != self.measurement_sha256
        {
            return Err(changed());
        }
        Ok(file)
    }

    pub(super) fn bytes(&self, intent: &Intent) -> Result<Vec<u8>, ApiError> {
        serde_json::to_vec(&json!({
            "schema":"vlite.seed-successor-deployment-approval/1",
            "operation_id":intent.operation_id, "request_digest":intent.request_digest,
            "tenant_id":intent.tenant_id, "approval":self
        }))
        .map_err(internal)
    }

    pub(super) fn record(&self, ops: &Operations, intent: &Intent) -> Result<Value, ApiError> {
        let name = ops.name(&intent.operation_id, REVIEW);
        let bytes = self.bytes(intent)?;
        ops.create(&name, &bytes)?;
        let (saved, etag) = ops.get(&name)?.ok_or_else(indeterminate)?;
        if saved != bytes || etag.trim().is_empty() {
            return Err(conflict(
                "successor_deployment_conflict",
                "a different deployment review is already recorded for this create",
            ));
        }
        Ok(json!({
            "stage":"deployment_reviewed", "qualified":false, "deployable":false,
            "deployment_approval_sha256":sha256_hex(&bytes),
            "next_step":"retain custody; independent encrypted capacity and platform admission are still required",
        }))
    }
}
