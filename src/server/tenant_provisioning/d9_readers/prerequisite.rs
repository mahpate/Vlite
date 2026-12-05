//! DD-009 decision 41 section 1.6, S3's and S2's reading of G's
//! `verify_prerequisite`, with no ancestry check. For each kind:
//! - the prerequisite's `protocol` must be the kind's compiled constant:
//!   S2's [`S2C_PROTOCOL`] for `s2-c`, [`S3B2_PROTOCOL`] beside `AttemptWork`
//!   for `s3-b2`, and [`CR_S4_1_PROTOCOL`] in K3's closure for `cr-s4-1`;
//! - the compiled acceptor policy (W1b) must be approved, and its entry for
//!   the kind must name that same protocol and each of the kind's accepted
//!   residuals by its name: S2's five for `s2-c`, RS7-B06-spool and D6's S6
//!   portions of B04-B09 for `s3-b2`, and S5's five for `cr-s4-1`;
//! - the evidence must be the run actor's retained W2 result for the
//!   entry's job at the candidate commit, checked by P3's shared W2
//!   verifier against the entry's required cases. A prerequisite carries no
//!   run or job of its own, so they are taken from the W2 result, and the
//!   verifier binds them to its raw run, job and log captures;
//! - the evidence carries no semantic digest. A W2 result has no original
//!   typed digest (G's `EvidenceRef`), so one would be a claim nothing here
//!   verifies.
//!
//! `implementation_commit == candidate_commit` is G's own check, and the W2
//! verifier binds the result's `head_sha` to both. In mode (b), `s2-c` also
//! needs S2's live member fact, which is S2's, composed by P5.
//!
//! Every refusal is G's 409 `qualification_missing`, naming the failed
//! check. A W2 verdict also names the kind, because P3's verifier also
//! checks S7. An error from `read` passes through unchanged.

use std::cell::Cell;

use axum::http::StatusCode;

use super::{
    policy::{AcceptorPolicy, PolicyStatus},
    s7::{S7Expectation, required_cases_sha256, verify_s7_result},
};
use crate::server::{
    ApiError,
    cloud_backup::work::S3B2_PROTOCOL,
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, CampaignBinding, Prerequisite, PrerequisiteKind, Repository, S7Counts,
        S7Evidence, Success,
    },
    reader_apply::closure::production::CR_S4_1_PROTOCOL,
    writer_authority::image::capacity::S2C_PROTOCOL,
};

/// W2's bound (section W2), as P3's verifier reads it.
const MAX_W2: u64 = 1_048_576;

/// A kind's compiled protocol, and the names of the residuals its policy
/// entry must carry.
fn compiled(kind: PrerequisiteKind) -> (&'static str, &'static [&'static str]) {
    match kind {
        // S2's five, by the names W1b's residual texts lead with.
        PrerequisiteKind::S2C => (
            S2C_PROTOCOL,
            &[
                "Fresh capacity",
                "Seed preflight",
                "F11",
                "F3",
                "RS7-F01-partial",
            ],
        ),
        PrerequisiteKind::S3B2 => (S3B2_PROTOCOL, &["RS7-B06-spool", "D6"]),
        // S5's five, by the names W1b's residual texts lead with.
        PrerequisiteKind::CrS41 => (
            CR_S4_1_PROTOCOL,
            &[
                "ReaderEnrollment",
                "K3's production adapters",
                "K4/K5/K6",
                "K2-M9",
                "Production reader evidence",
            ],
        ),
    }
}

/// Whether a residual's `text` names `name`: it starts with the name, and
/// ends there or goes on with a character no name continues with. So `D6`
/// names `D6: ...` but not `D60: ...`.
fn names(text: &str, name: &str) -> bool {
    text.strip_prefix(name).is_some_and(|rest| {
        rest.chars()
            .next()
            .is_none_or(|next| !(next.is_ascii_alphanumeric() || matches!(next, '-' | '_' | '/')))
    })
}

/// Verify `prerequisite` for the trusted `binding` under the compiled,
/// parsed acceptor policy, reading retained artifacts through `read`
/// (G's content-address checks, within the bound it is given).
#[allow(clippy::type_complexity, reason = "P3's fixed evidence-reader API")]
pub(in crate::server::tenant_provisioning) fn verify_prerequisite(
    binding: &CampaignBinding,
    prerequisite: &Prerequisite,
    policy: &AcceptorPolicy,
    read: &dyn Fn(&ArtifactRef, u64) -> Result<Vec<u8>, ApiError>,
) -> Result<(), ApiError> {
    let kind = prerequisite.kind;
    let (protocol, residuals) = compiled(kind);
    if prerequisite.protocol != protocol {
        return Err(missing("prerequisite protocol is not the compiled one"));
    }
    if policy.status != PolicyStatus::Approved {
        return Err(missing("prerequisite acceptor policy is not approved"));
    }
    let Some(entry) = policy.capabilities.iter().find(|entry| entry.kind == kind) else {
        return Err(missing("prerequisite has no acceptor policy entry"));
    };
    if entry.protocol != protocol {
        return Err(missing("prerequisite policy entry names another protocol"));
    }
    if !residuals
        .iter()
        .all(|name| entry.residuals.iter().any(|text| names(text, name)))
    {
        return Err(missing(
            "prerequisite policy entry does not name its accepted residuals",
        ));
    }
    if prerequisite.evidence.semantic_digest.is_some() {
        return Err(missing(
            "prerequisite evidence carries a semantic digest nothing verifies",
        ));
    }
    let artifact = &prerequisite.evidence.artifact;
    let w2: serde_json::Value = serde_json::from_slice(&read(artifact, MAX_W2)?)
        .map_err(|_| missing("prerequisite W2 result is malformed"))?;
    let number = |pointer: &str| w2.pointer(pointer).and_then(serde_json::Value::as_u64);
    let (Some(run), Some(attempt), Some(job), Some(workflow_commit)) = (
        number("/run/id"),
        number("/run/attempt"),
        number("/job/id"),
        w2.pointer("/workflow/commit")
            .and_then(serde_json::Value::as_str),
    ) else {
        return Err(missing(
            "prerequisite W2 result names no run, job or workflow",
        ));
    };
    let counts: S7Counts = serde_json::from_value(w2["counts"].clone())
        .map_err(|_| missing("prerequisite W2 result has no counts"))?;
    let required: Vec<(&str, &str)> = entry
        .required_cases
        .iter()
        .map(|case| (case.target.as_str(), case.case.as_str()))
        .collect();
    let evidence = S7Evidence {
        repository: Repository::Only,
        implementation_commit: prerequisite.implementation_commit.clone(),
        workflow_commit: workflow_commit.to_owned(),
        ci_run_id: run,
        run_attempt: attempt,
        job_id: job,
        job_name: entry.job_name.clone(),
        conclusion: Success::Only,
        counts,
        required_cases_sha256: required_cases_sha256(&required)?,
        retained_result: artifact.clone(),
    };
    let unread = Cell::new(false);
    let tracked =
        |artifact: &ArtifactRef, max: u64| read(artifact, max).inspect_err(|_| unread.set(true));
    let expected = S7Expectation {
        repository: &policy.repository,
        workflow_path: &policy.s7.workflow_path,
        job_name: &entry.job_name,
        required: &required,
    };
    verify_s7_result(binding, &evidence, &expected, &tracked).map_err(|error| {
        if unread.get() {
            error
        } else {
            missing(&format!(
                "prerequisite {kind:?} W2 result refused ({})",
                error.message
            ))
        }
    })
}

fn missing(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 packet G: D9 {what}; qualification refused before suffix effects"),
    )
}

#[cfg(test)]
#[path = "prerequisite_tests.rs"]
mod tests;
