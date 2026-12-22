//! Conditional operator review, separate from both the five-file
//! configuration approval and the platform's independent admission.
use super::*;

const REVIEW: &str = "successor-deployment-approval.json";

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
