//! DD-009 decision 41 section 1.1 (packet P2, S2's reading): G's `runtime()`
//! for `s8-campaign`. The executable is observed, a fresh SHA-256 of the
//! running file on every call; OS and architecture are the ones compiled
//! into it. The filesystem and the image digest are attributed, not
//! observed: the filesystem is the admitted capacity file's, which w0
//! matched against a `statfs` of its real root before it registered, and the
//! digest is the run actor's retained image receipt's (W7,
//! `vlite.s8-image-receipt/3`), only when the receipt maps that digest to
//! the running executable. Residual: v1 proves the executable, not the
//! image's other layers.
#![allow(dead_code)] // P5 delegates `TrustedInvocation::runtime` here.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::capacity::{Successor, missing};
use crate::server::{
    ApiError,
    cloud_backup::{ObjectStore, StoreError},
    failover::operations::phase_two::lifecycle::suffix::qualification::{Platform, Runtime},
    writer_authority::image::capacity::{CapacityFile, fresh_binary_sha256},
};

#[cfg(test)]
mod tests;

/// W7's schema.
pub(in crate::server) const IMAGE_RECEIPT_SCHEMA: &str = "vlite.s8-image-receipt/3";
/// The most bytes of one image receipt.
pub(in crate::server) const MAX_IMAGE_RECEIPT_BYTES: u64 = 16 * 1024;
/// The receipt's build platform (OCI), which maps explicitly to Rust's
/// `linux` and `x86_64`.
const IMAGE_PLATFORM: &str = "linux/amd64";
const IMAGE_OS: &str = "linux";
const IMAGE_ARCHITECTURE: &str = "x86_64";
const ATTRIBUTED: &str = "the image digest and the filesystem are attributed, not observed";

/// W7, `vlite.s8-image-receipt/3`: the harness's phase-1 receipt plus the
/// SHA-256 of `/usr/local/bin/vlite-server` inside the image at `digest`
/// and the ACR run that hashed it. Closed, and canonical under the
/// restricted JCS profile: every value is printable ASCII, and the fields
/// are declared in JCS order, so the exact bytes re-encode identically.
/// Only `schema`, `runId`, `candidateSha`, `digest`, `binary_sha256`,
/// `binary_run_id` and `platform` are interpreted; the rest is harness
/// provenance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ImageReceipt {
    #[serde(rename = "baselineSha256")]
    pub baseline_sha256: String,
    pub binary_run_id: String,
    pub binary_sha256: String,
    #[serde(rename = "buildArgs")]
    pub build_args: Vec<String>,
    #[serde(rename = "buildRunId")]
    pub build_run_id: String,
    #[serde(rename = "builtAt")]
    pub built_at: String,
    #[serde(rename = "candidateSha")]
    pub candidate_sha: String,
    pub digest: String,
    pub dockerfile: String,
    #[serde(rename = "loginServer")]
    pub login_server: String,
    #[serde(rename = "phase1PlanSha256")]
    pub phase1_plan_sha256: String,
    pub platform: String,
    #[serde(rename = "registryBodySha256")]
    pub registry_body_sha256: String,
    #[serde(rename = "registryId")]
    pub registry_id: String,
    #[serde(rename = "registryOperationId")]
    pub registry_operation_id: String,
    #[serde(rename = "registryTags")]
    pub registry_tags: BTreeMap<String, String>,
    pub repository: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    pub schema: String,
    pub tag: String,
    pub target: String,
}

impl ImageReceipt {
    /// Every string the receipt holds, keys included.
    fn strings(&self) -> impl Iterator<Item = &str> {
        [
            &self.baseline_sha256,
            &self.binary_run_id,
            &self.binary_sha256,
            &self.build_run_id,
            &self.built_at,
            &self.candidate_sha,
            &self.digest,
            &self.dockerfile,
            &self.login_server,
            &self.phase1_plan_sha256,
            &self.platform,
            &self.registry_body_sha256,
            &self.registry_id,
            &self.registry_operation_id,
            &self.repository,
            &self.run_id,
            &self.schema,
            &self.tag,
            &self.target,
        ]
        .into_iter()
        .chain(&self.build_args)
        .chain(
            self.registry_tags
                .iter()
                .flat_map(|(key, value)| [key, value]),
        )
        .map(String::as_str)
    }
}

/// This process as G's `runtime()` observes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Process {
    pub os: String,
    pub architecture: String,
    /// The running executable's SHA-256, `None` when it cannot be read.
    pub binary_sha256: Option<String>,
}

impl Process {
    /// Now: `std::env::consts` and a fresh, unmemoized hash of the running
    /// executable.
    pub(in crate::server) fn observe() -> Self {
        Self {
            os: std::env::consts::OS.into(),
            architecture: std::env::consts::ARCH.into(),
            binary_sha256: fresh_binary_sha256(),
        }
    }
}

/// W7's exact bytes, read once from `name` in the evidence store (W1b's
/// `locators.image_receipt` under the evidence prefix), at most
/// [`MAX_IMAGE_RECEIPT_BYTES`]. Absent or unreadable refuses.
pub(in crate::server) fn read_image_receipt(
    evidence: &dyn ObjectStore,
    name: &str,
) -> Result<Vec<u8>, ApiError> {
    match evidence.get(name, MAX_IMAGE_RECEIPT_BYTES) {
        Ok(blob) if blob.bytes.len() as u64 <= MAX_IMAGE_RECEIPT_BYTES => Ok(blob.bytes),
        Ok(_) | Err(StoreError::TooLarge) => {
            Err(missing("image receipt (W7) is larger than its bound"))
        }
        Err(StoreError::NotFound) => Err(missing("image receipt (W7) is not retained")),
        Err(error) => Err(missing(&format!(
            "image receipt (W7) could not be read ({error:?})"
        ))),
    }
}

/// W7 decoded strictly and bound to this campaign: closed, canonical,
/// printable ASCII, its schema, `runId` the binding's `run_id`,
/// `candidateSha` the binding's `candidate_commit`, a `sha256:` digest, a
/// SHA-256 executable hash, an ACR run ID and the `linux/amd64` platform.
pub(in crate::server) fn image_receipt(
    bytes: &[u8],
    run_id: &str,
    candidate_commit: &str,
) -> Result<ImageReceipt, ApiError> {
    let invalid = || missing("image receipt (W7) is not a canonical vlite.s8-image-receipt/3");
    if bytes.len() as u64 > MAX_IMAGE_RECEIPT_BYTES {
        return Err(invalid());
    }
    let receipt: ImageReceipt = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if serde_json::to_vec(&receipt).ok().as_deref() != Some(bytes)
        || receipt
            .strings()
            .any(|text| !text.bytes().all(|b| (0x20..=0x7e).contains(&b)))
        || receipt.schema != IMAGE_RECEIPT_SCHEMA
    {
        return Err(invalid());
    }
    if !receipt
        .digest
        .strip_prefix("sha256:")
        .is_some_and(sha256_hex)
        || !sha256_hex(&receipt.binary_sha256)
        || !(1..=32).contains(&receipt.binary_run_id.len())
        || !receipt
            .binary_run_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric())
        || receipt.platform != IMAGE_PLATFORM
    {
        return Err(missing(
            "image receipt (W7) names no image digest, executable hash, hashing run or linux/amd64 platform",
        ));
    }
    if receipt.run_id != run_id || receipt.candidate_sha != candidate_commit {
        return Err(missing(
            "image receipt (W7) is another campaign's or another candidate's",
        ));
    }
    Ok(receipt)
}

/// G's `runtime()` (decision 41 section 1.1): the image digest W7 maps to
/// the running executable, that executable's fresh hash, and the platform:
/// this process's OS and architecture, and the filesystem of the capacity
/// file `successor` admitted. Refuses unless W7 is bound to this campaign
/// and names exactly this executable, the process runs on W7's platform,
/// and, in mode (b), the executable is the successor member's.
pub(in crate::server) fn runtime_observation(
    receipt: &[u8],
    run_id: &str,
    candidate_commit: &str,
    process: &Process,
    successor: &Successor,
) -> Result<Runtime, ApiError> {
    let receipt = image_receipt(receipt, run_id, candidate_commit)?;
    let binary = process
        .binary_sha256
        .clone()
        .ok_or_else(|| missing("running executable could not be hashed"))?;
    if receipt.binary_sha256 != binary {
        return Err(missing(&format!(
            "image receipt (W7) maps its digest to another executable than the running one; {ATTRIBUTED}"
        )));
    }
    if let Successor::Claimed(claimed) = successor
        && claimed.member.binary_sha256 != binary
    {
        return Err(missing(
            "running executable is not the claimed successor's executable",
        ));
    }
    if process.os != IMAGE_OS || process.architecture != IMAGE_ARCHITECTURE {
        return Err(missing(
            "running process is not on the image receipt's linux/amd64 platform",
        ));
    }
    let file = CapacityFile::parse(successor.file()).map_err(|_| {
        missing(&format!(
            "admitted capacity file does not parse; {ATTRIBUTED}"
        ))
    })?;
    Ok(Runtime {
        image_digest: receipt.digest,
        binary_sha256: binary,
        platform: Platform {
            os: process.os.clone(),
            architecture: process.architecture.clone(),
            filesystem: file.platform.filesystem,
        },
    })
}

fn sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
