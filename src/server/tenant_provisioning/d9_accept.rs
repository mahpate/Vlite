#![cfg_attr(not(test), allow(dead_code))] // DD-009 decision 41 P5: S5 wires the CLI arm and the production ports.

use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, azure::ManagedIdentityClaims},
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, CampaignBinding, D9Acceptance, LiveBindings, acceptance_key, decode_candidate,
        publish_acceptance,
    },
    tenant_provisioning::{
        d9_readers::authorize::acceptor_from_claims,
        drv_request::{self, D9Values, Expected},
        no_reader_sources::VerifiedCampaignC4,
    },
};

/// What d9-accept needs from its connection, before the invocation is
/// assembled. Production: the stores `connect` connects from the four
/// projected target files, and the token the process acquired.
pub(in crate::server) trait D9Connection {
    /// The evidence pair: its store and scope prefix (P4's single container).
    fn evidence(&self) -> (&dyn ObjectStore, &str);
    /// The claims of the managed-identity token this process acquired for
    /// its operations-store connection (decision 41 section 1.5, item 1).
    fn claims(&self) -> Result<ManagedIdentityClaims, ApiError>;
    /// `connect`'s assembly and checks for `binding` and this C4 pair.
    /// Reads only.
    fn assemble(
        &self,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
    ) -> Result<Box<dyn D9Invocation + '_>, ApiError>;
}

/// One assembled d9-accept invocation.
pub(in crate::server) trait D9Invocation {
    /// G's live bindings over this invocation.
    fn live(&self) -> &dyn LiveBindings;
    /// B's `C4Expected::SeedPreflight` verification of this invocation's
    /// C4 pair. It writes B's consumption record.
    fn verify_seed_preflight(&self) -> Result<VerifiedCampaignC4, ApiError>;
}

pub(in crate::server) struct D9Args<'a> {
    /// `--tenant`, fixed in the job template.
    pub tenant: &'a str,
    /// `--request <n>`, fixed in the job template.
    pub n: u64,
}

/// `tenant-deployment d9-accept` (decision 41 section 1.8; addendum
/// sections C-E for `d9`).
pub(in crate::server) fn accept(
    args: &D9Args<'_>,
    connection: &dyn D9Connection,
) -> Result<D9Acceptance, ApiError> {
    let (evidence, prefix) = connection.evidence();
    let request = drv_request::read::<D9Values>(
        evidence,
        prefix,
        &Expected {
            run_id: None,
            tenant_id: args.tenant,
            binding_digest: None,
            step: "d9",
            n: args.n,
        },
    )?;
    let values = &request.values;
    let bytes = drv_request::read_artifact(
        evidence,
        prefix,
        "candidate",
        &values.candidate,
        1024 * 1024,
    )?;
    let (candidate, digest) = decode_candidate(&bytes)?;
    if candidate.binding.scope.tenant_id != args.tenant {
        return Err(mismatch(args, "tenant_id"));
    }
    if request.run_id != candidate.binding.run_id {
        return Err(mismatch(args, "run_id"));
    }
    if request.binding_digest != candidate.c4.binding_digest {
        return Err(mismatch(args, "binding_digest"));
    }
    if values.expected_candidate_digest != digest {
        return Err(mismatch(args, "expected_candidate_digest"));
    }
    if acceptance_key(&candidate.binding)?
        != format!("dd009-d9/acceptances/{}.json", values.idempotency_key)
    {
        return Err(mismatch(args, "idempotency_key"));
    }
    let acceptor = acceptor_from_claims(&connection.claims()?, &candidate.binding)?;
    let invocation = connection.assemble(
        &candidate.binding,
        &candidate.c4.foundation,
        &values.c4_packet,
    )?;
    let (store, root) = invocation.live().operations_store()?;
    drv_request::consume(store, root, &request)?;
    let c4 = invocation.verify_seed_preflight()?;
    if c4.binding_digest() != &request.binding_digest {
        return Err(mismatch(args, "binding_digest"));
    }
    publish_acceptance(store, root, &candidate, &acceptor, &c4, invocation.live())
}

fn mismatch(args: &D9Args<'_>, field: &str) -> ApiError {
    ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "drv_request_mismatch",
        format!(
            "DD-009 W6 request d9/{}: {field} differs from trusted input",
            args.n
        ),
    )
}

#[cfg(test)]
#[path = "d9_accept_tests.rs"]
mod tests;
