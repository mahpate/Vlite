//! Preserve the checked successor identity across guard release. A record
//! alone grants nothing: its exact digest must be the sealed Create proof.
use super::*;
use crate::server::reader_apply::enrollment::VerifiedEnrollment;
use crate::server::tenant_provisioning::binding::Binding;

const SCHEMA: &str = "vlite.seed-successor-activation/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Witness {
    inputs_sha256: String,
    guard_sha256: String,
    enrollment_sha256: String,
    projected_sha256: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Activation {
    schema: String,
    readiness_sha256: String,
    witness: Witness,
}

// Derived from the sealed handoff, never serialized into the activation record.
#[derive(PartialEq, Eq)]
pub(in crate::server::tenant_provisioning) struct Installed {
    activation: Activation,
    header: Vec<u8>,
}

// Keep the live admission check separate from the value-free record.
pub(in crate::server::tenant_provisioning) struct Candidate {
    activation: Activation,
    pending: projection::Pending,
    publisher: projection::Publisher,
    version: String,
    sets: Sets,
    verified: VerifiedEnrollment,
}

impl std::fmt::Debug for Candidate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.activation.fmt(f)
    }
}

fn unproven() -> ApiError {
    conflict(
        "successor_activation_unproven",
        "the activated writer must match the original bootstrap, delivery and claim",
    )
}

// The reader has its own target identity. Bind the shared receipts, not
// the writer's target file or the mutable authority head and revision.
fn enrollment(verified: &VerifiedEnrollment, owner_version: &str) -> Result<String, ApiError> {
    let binding = verified.binding();
    digest(&(
        &binding.claim,
        &binding.first_head,
        &binding.writer_id,
        binding.epoch,
        owner_version,
    ))
}

pub(super) struct Inputs<'a> {
    pub binding: &'a Binding,
    pub handoff: &'a HandoffManifest,
    pub journal: &'a Journal,
    pub receipt: &'a str,
    pub record: &'a authority::Record,
    pub configuration: &'a (Vec<u8>, String),
    pub delivery: (String, String),
}

impl Inputs<'_> {
    // The delivery names the deployment review's digest and ETag. Closing
    // the journal changes its generation, never its fence or settled steps.
    fn commitment(&self) -> Result<String, ApiError> {
        digest(&(
            self.binding,
            self.handoff,
            self.journal.fence,
            &self.journal.steps,
            self.receipt,
            self.record,
            sha256_hex(&self.configuration.0),
            &self.configuration.1,
            &self.delivery,
        ))
    }
}

fn inputs(ops: &Operations, intent: &Intent, closed: bool) -> Result<(String, Vec<u8>), ApiError> {
    let op = &intent.operation_id;
    let journal = ops.journal(op)?;
    let binding = ops.binding(op)?.ok_or_else(unproven)?;
    let target = &binding.target;
    let (handoff, database) = published_database(ops, &Handoff::for_operations(ops)?, op)?;
    // The committed database digest covers the exact encrypted log header
    // authenticated at bootstrap. The live manifest must still match it.
    let header = database
        .get(..crate::format::HEADER_SIZE as usize + crate::crypto::DESCRIPTOR_SIZE)
        .ok_or_else(unproven)?
        .to_vec();
    drop(database);
    let (objects, root) = transfer::journal(ops);
    let Stage::Landed {
        epoch: 2,
        headless: false,
        receipt,
        record,
    } = lifecycle::landed(objects, &root, &intent.principal, op, target)?
    else {
        return Err(unproven());
    };
    if journal.closed != closed
        || journal.bootstrap_excluded
        || journal.suffix.is_some()
        || journal.attempt.as_deref() != Some(admin::SEED_ATTEMPT)
        || !matches!(journal.steps.as_slice(), [_, bootstrap, transfer]
            if bootstrap.action.operation == BOOTSTRAP && transfer.action.operation == TRANSFER
                && matches!(&transfer.outcome, StepOutcome::Settled { observed } if observed == &receipt))
        || binding.tenant != intent.tenant_id
        || binding.request_digest != intent.request_digest
        || target.app_resource_id != handoff.destination.writer
        || target.lineage != cloud_backup::lineage_hex(handoff.receipt.lineage)
        || record.writer_profile != Some(WriterProfile::DisposableV1)
        || delivery::recorded(ops, op)?
    {
        return Err(unproven());
    }
    let configuration = ops.get(&ops.name(op, APPROVAL))?.ok_or_else(unproven)?;
    let reviewed = deployment::Reviewed::load(ops, intent)?;
    let commitment = Inputs {
        binding: &binding,
        handoff: &handoff,
        journal: &journal,
        receipt: &receipt,
        record: &record,
        configuration: &configuration,
        delivery: reviewed.delivery_binding(ops, intent)?,
    }
    .commitment()?;
    Ok((commitment, header))
}

impl Witness {
    pub(super) fn observed(
        inputs: Inputs<'_>,
        original: &Original,
        verified: &VerifiedEnrollment,
        guard: &(guard::Guard, String),
        owner_version: &str,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            inputs_sha256: inputs.commitment()?,
            guard_sha256: digest(guard)?,
            enrollment_sha256: enrollment(verified, owner_version)?,
            projected_sha256: original.writer_binding()["projected_sha256"]
                .as_str()
                .ok_or_else(unproven)?
                .to_owned(),
        })
    }

    pub(super) fn bind(
        &self,
        mut proof: Proof,
        publisher: &projection::Publisher,
        pending: &projection::Pending,
        version: &str,
        enrollment: reader_inputs::CredentialEnrollment<'_>,
    ) -> Result<Proof, ApiError> {
        if !proof.clocked {
            return Ok(proof);
        }
        let activation = Activation {
            schema: SCHEMA.into(),
            readiness_sha256: proof.digest,
            witness: self.clone(),
        };
        proof.digest = digest(&activation)?;
        proof.successor = Some(Box::new(Candidate {
            activation,
            pending: pending.clone(),
            publisher: publisher.clone(),
            version: version.into(),
            sets: enrollment.port.clone(),
            verified: enrollment.verified.clone(),
        }));
        Ok(proof)
    }
}

impl Candidate {
    fn name(ops: &Operations, intent: &Intent, proof: &str) -> Result<String, ApiError> {
        if !is_hex(proof, 64) {
            return Err(unproven());
        }
        Ok(ops.name(
            &intent.operation_id,
            &format!("successor-activation-{proof}.json"),
        ))
    }

    pub(in crate::server::tenant_provisioning) fn retain(
        &self,
        ops: &Operations,
        guards: &Guards,
        snapshot: &Snapshot,
        intent: &Intent,
        proof: &str,
    ) -> Result<(), ApiError> {
        let name = Self::name(ops, intent, proof)?;
        let bytes = serde_json::to_vec(&self.activation).map_err(internal)?;
        let witness = &self.activation.witness;
        let check = || {
            self.verified.reverify(&self.sets)?;
            self.activation
                .check_enrollment(reader_inputs::CredentialEnrollment {
                    port: &self.sets,
                    verified: &self.verified,
                })?;
            if self.sets.read_authority()?.ok_or_else(unproven)?.etag
                != self.verified.binding().authority_etag
                || digest(&guards.version()?.ok_or_else(unproven)?)? != witness.guard_sha256
                || self
                    .publisher
                    .observe_pending(&intent.tenant_id, &self.pending, snapshot, unix_ms)?
                    .1
                    != self.version
            {
                return Err(unproven());
            }
            Ok(())
        };
        if snapshot.writer_profile(&intent.tenant_id) != Some(WriterProfile::DisposableV1)
            || sha256_hex(&bytes) != proof
            || witness.inputs_sha256 != inputs(ops, intent, false)?.0
        {
            return Err(unproven());
        }
        check()?;
        ops.create(&name, &bytes)?;
        let (saved, version) = ops.get(&name)?.ok_or_else(indeterminate)?;
        if saved != bytes
            || version.trim().is_empty()
            || witness.inputs_sha256 != inputs(ops, intent, false)?.0
        {
            return Err(unproven());
        }
        check()
    }
}

impl Installed {
    pub(in crate::server::tenant_provisioning) fn load(
        ops: &Operations,
        intent: &Intent,
        receipt: &Receipt,
        writer: &str,
    ) -> Result<Self, ApiError> {
        let name = Candidate::name(ops, intent, &receipt.proof_digest)?;
        let (bytes, version) = ops.get(&name)?.ok_or_else(unproven)?;
        let saved: Activation = Operations::parse(&bytes)?;
        if saved.schema != SCHEMA
            || version.trim().is_empty()
            || receipt.epoch != 2
            || sha256_hex(&bytes) != receipt.proof_digest
            || !ops.binding(&intent.operation_id)?.is_some_and(|b| {
                b.target.app_resource_id == writer
                    && b.target.lineage == cloud_backup::lineage_hex(receipt.lineage)
            })
        {
            return Err(unproven());
        }
        let (commitment, header) = inputs(ops, intent, true)?;
        if saved.witness.inputs_sha256 != commitment {
            return Err(unproven());
        }
        Ok(Self {
            activation: saved,
            header,
        })
    }

    pub(in crate::server::tenant_provisioning) fn projected_sha256(&self) -> &str {
        &self.activation.witness.projected_sha256
    }

    pub(in crate::server::tenant_provisioning) fn check_enrollment(
        &self,
        proof: reader_inputs::CredentialEnrollment<'_>,
    ) -> Result<String, ApiError> {
        self.activation.check_enrollment(proof)
    }

    pub(in crate::server::tenant_provisioning) fn admit_reader(
        &self,
        proof: reader_inputs::CredentialEnrollment<'_>,
        body: &Value,
        capacity_bytes: u64,
    ) -> Result<(), ApiError> {
        let allowance = reader_allowance(body)?;
        self.check_enrollment(proof)?;
        let current = proof.current()?;
        let archive = proof.port.installed_archive(&current.record)?;
        archive.check_initial_follower(&self.header, capacity_bytes, allowance)?;
        proof.verified.reverify(proof.port)?;
        self.check_enrollment(proof)?;
        proof.current()?;
        Ok(())
    }
}

impl Activation {
    fn check_enrollment(
        &self,
        proof: reader_inputs::CredentialEnrollment<'_>,
    ) -> Result<String, ApiError> {
        let (store, prefix) = proof.port.coordination();
        let (owner, version) = Sets::read_owner(&*store, &prefix)?.ok_or_else(unproven)?;
        if version.trim().is_empty()
            || owner != proof.verified.target().installation_id
            || self.witness.enrollment_sha256 != enrollment(proof.verified, &version)?
        {
            return Err(unproven());
        }
        Ok(version)
    }
}
