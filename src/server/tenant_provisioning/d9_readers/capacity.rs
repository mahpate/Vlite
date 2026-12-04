//! DD-009 decision 41 section 1.2 (packet P2, S2's reading): G's
//! `capacity_file()` and `verify_capacity()` for `s8-campaign`, and the
//! successor both modes resolve, from live authority state on every call.
//!
//! - **Mode (a), seed preflight** (D9 publication): only while the
//!   authority record has no `base`, and E has no S2 attempt evidence
//!   (`writer-attempts/v1/e-<E>/claim.json` and E's membership head are both
//!   NotFound). The capacity file is the candidate's retained one. Its
//!   verification is attributed, not observed: the approved record, the
//!   measurement and the generator's output, admitted on the measured
//!   volume.
//! - **Mode (b)** otherwise, and at every `work`: the successor is the
//!   record's E and writer, E's `claim.json`, its attempt nonce and that
//!   member of E's membership, never the latest member. Before w0's claim
//!   it refuses (pending). The capacity file is the one in the successor's
//!   capacity record (`members/<nonce>.capacity.json`, W4), and the record's
//!   claim-time sample must admit.
//!
//! "Fresh" in v1 is that claim-time sample, taken under the volume's ledger
//! lock just before the claim, plus C2's re-sample and 507 on every
//! reservation while serving. Residual: no headroom proof at D9 time.
#![allow(dead_code)] // P5 delegates G's capacity readers here.

use std::sync::Arc;

use axum::http::StatusCode;
use base64::{Engine as _, prelude::BASE64_STANDARD};

use crate::server::{
    ApiError,
    authority::AuthorityStore,
    cloud_backup::{ObjectStore, StoreError, sha_hex},
    image_quarantine::{CapacitySample, Peak},
    writer_authority::image::{
        self,
        capacity::{CapacityFile, admit, generator},
        membership::{ClaimCapacity, MAX_OBJECT_BYTES, Member, Membership},
    },
};

#[cfg(test)]
pub(super) mod tests;

/// G's refusal, naming the check that failed: 409 `qualification_missing`.
pub(in crate::server) fn missing(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 decision 41 (S2): D9 {what}; qualification refused before suffix effects"),
    )
}

/// G's call point (decision 41 section 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum CallPoint {
    /// D9 publication at seed preflight: mode (a) while S2's guard holds,
    /// mode (b) otherwise.
    Publication,
    /// Every `work`, staged or later: mode (b) only.
    Work,
}

/// The successor G's capacity and runtime readers verify against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Successor {
    /// Mode (a): writer epoch `epoch` has no S2 attempt evidence and no
    /// transfer froze a head; `file` is the candidate's retained capacity
    /// file, exactly.
    Seed { epoch: u64, file: Vec<u8> },
    /// Mode (b): the attempt that claimed the record's epoch.
    Claimed(Box<Claimed>),
}

/// Mode (b)'s successor, resolved from its claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Claimed {
    pub epoch: u64,
    pub member: Member,
    /// Its capacity record, verified against `member`.
    pub record: ClaimCapacity,
    /// The record's capacity file, exactly: its digest is the member's
    /// `capacity_profile_digest`.
    pub file: Vec<u8>,
    /// The claim receipt's time.
    pub claimed_unix_ms: u64,
}

impl Successor {
    /// The admitted capacity file's exact bytes: G's `capacity_file()`.
    pub(in crate::server) fn file(&self) -> &[u8] {
        match self {
            Self::Seed { file, .. } => file,
            Self::Claimed(claimed) => &claimed.file,
        }
    }
}

/// G's `capacity_file()` at `point` (decision 41 section 1.2): the
/// successor's admitted capacity file, exactly. In mode (a) it is the
/// candidate's retained file; in mode (b), the one in the claimed member's
/// capacity record, whose digest is the member's measurement digest.
pub(in crate::server) fn capacity_bytes(
    authority: Arc<dyn ObjectStore>,
    prefix: &str,
    point: CallPoint,
    retained_file: &dyn Fn() -> Result<Vec<u8>, ApiError>,
) -> Result<Vec<u8>, ApiError> {
    Ok(successor(authority, prefix, point, retained_file)?
        .file()
        .to_vec())
}

/// Decision 41 section 1: the successor at `point`, read afresh from the
/// authority store under `prefix`. `retained_file` reads the candidate's
/// retained capacity file (G's `artifact()`), and is called only in mode
/// (a). Any read that fails, and any S2 evidence that does not resolve one
/// successor exactly, refuses.
pub(in crate::server) fn successor(
    authority: Arc<dyn ObjectStore>,
    prefix: &str,
    point: CallPoint,
    retained_file: &dyn Fn() -> Result<Vec<u8>, ApiError>,
) -> Result<Successor, ApiError> {
    let record = AuthorityStore::new(authority.clone(), prefix.to_owned())
        .read()
        .map_err(|error| {
            missing(&format!(
                "successor: the authority record could not be read ({})",
                ApiError::from(error).code
            ))
        })?
        .record;
    let epoch = record.epoch;
    let objects = authority.as_ref();
    let unreadable = |what: &str, error: StoreError| {
        missing(&format!("successor: {what} could not be read ({error:?})"))
    };
    let claim = match objects.get(
        &image::coordination_name(prefix, epoch, image::CLAIM_FILE),
        MAX_OBJECT_BYTES,
    ) {
        Ok(blob) => Some(blob.bytes),
        Err(StoreError::NotFound) => None,
        Err(error) => return Err(unreadable("the epoch's claim receipt", error)),
    };
    let membership = Membership::open(objects, prefix, epoch)
        .map_err(|_| missing("successor: the epoch's membership cannot be named"))?;
    if point == CallPoint::Publication && record.base.is_none() && claim.is_none() {
        match objects.get(&membership.head_name(), MAX_OBJECT_BYTES) {
            Err(StoreError::NotFound) => {
                return Ok(Successor::Seed {
                    epoch,
                    file: retained_file()?,
                });
            }
            Ok(_) => {}
            Err(error) => return Err(unreadable("the epoch's membership head", error)),
        }
    }
    let claim = claim.ok_or_else(|| {
        missing(&format!(
            "successor: writer epoch {epoch} has no claim yet (pending): wait for w0's claim"
        ))
    })?;
    let receipt = image::decode_claim_receipt(&claim)
        .map_err(|_| missing("successor: the epoch's claim receipt is not one"))?;
    if receipt.claim_epoch != epoch
        || receipt.attempt.epoch != epoch
        || record.writer_id.as_deref() != Some(receipt.writer_id.as_str())
    {
        return Err(missing(
            "successor: the epoch's claim receipt does not name the authority record's writer",
        ));
    }
    let (member, request) = membership
        .lookup(&receipt.attempt.nonce)
        .map_err(|error| missing(&format!("successor: no member claimed ({error:?})")))?;
    if request.is_none()
        || member.expected.revision != receipt.attempt.revision
        || member.expected.etag != receipt.attempt.etag
        || member.expected.base != receipt.attempt.base
    {
        return Err(missing(
            "successor: the claimed member's request or observation is not the claim's",
        ));
    }
    let capacity = membership
        .capacity(&member)
        .map_err(|error| {
            missing(&format!(
                "successor: the capacity record does not verify ({error:?})"
            ))
        })?
        .ok_or_else(|| missing("successor: the claimed member published no capacity record"))?;
    let file = BASE64_STANDARD
        .decode(&capacity.capacity_file)
        .map_err(|_| missing("successor: the capacity record's file does not decode"))?;
    Ok(Successor::Claimed(Box::new(Claimed {
        epoch,
        member,
        record: capacity,
        file,
        claimed_unix_ms: receipt.claimed_unix_ms,
    })))
}

/// What `verify_capacity()` checks the admitted file against, besides its
/// successor: the candidate's retained measurement manifest line and
/// approved capacity record (G's `artifact()`, exactly), W1b's
/// `capacity.approved_records`, and the trusted clock.
pub(in crate::server) struct Approval<'a> {
    pub measurement: &'a [u8],
    pub approved_record: &'a [u8],
    pub approved_records: &'a [String],
    pub now_unix_ms: u64,
}

/// G's `verify_capacity()` (decision 41 section 1.2) for `file`, the
/// parsed bytes `successor` admitted:
/// - the approved record's SHA-256 is in W1b's list;
/// - the generator (P2c) regenerates exactly the admitted bytes from that
///   record and the retained measurement;
/// - a fresh volume of the measured size admits the restore's peak, which
///   implies admission at a zero peak (attributed, not observed);
/// - in mode (b), the successor's capacity record is that file's, its
///   claim-time sample admits at a zero peak, and it was sampled no later
///   than its claim, which is no later than now.
pub(in crate::server) fn verify_capacity(
    successor: &Successor,
    file: &CapacityFile,
    approval: &Approval<'_>,
) -> Result<(), ApiError> {
    if file.bytes() != successor.file() {
        return Err(missing("capacity: the parsed file is not the admitted one"));
    }
    let approved_record = sha_hex(approval.approved_record);
    if !approval
        .approved_records
        .iter()
        .any(|approved| *approved == approved_record)
    {
        return Err(missing(
            "capacity: the approved record is not listed in the committed acceptor policy",
        ));
    }
    let generated = generator::generate(approval.approved_record, approval.measurement)
        .map_err(|reason| {
            missing(&format!(
                "capacity: the approved record and measurement do not generate a capacity file ({reason})"
            ))
        })?;
    if generated != successor.file() {
        return Err(missing(
            "capacity: the admitted file is not the one its approved record and measurement generate",
        ));
    }
    let volume = generator::measured_volume(approval.measurement)
        .map_err(|reason| missing(&format!("capacity: the measurement ({reason})")))?;
    let fresh = CapacitySample {
        writer_profile: "disposable-v1".into(),
        volume: String::new(),
        used: 0,
        reserved: 0,
        overhead: file.overhead_bytes,
        budget: file.budget_bytes,
        available_bytes: volume.available_bytes,
        available_inodes: volume.available_inodes,
        reserved_inodes: 0,
        free_reserve: file.free_reserve_bytes,
        revision: 0,
        measurement: Some(file.measurement()),
    };
    let peak = Peak {
        additional_bytes: file.restore_envelope.additional_peak_bytes,
        inodes: file.restore_envelope.additional_peak_inodes,
    };
    admit(&fresh, &peak).map_err(|_| {
        missing(
            "capacity: a fresh volume of the measured size cannot admit the restore's peak (attributed, not observed)",
        )
    })?;
    let Successor::Claimed(claimed) = successor else {
        return Ok(());
    };
    let record = &claimed.record;
    let zero = Peak {
        additional_bytes: 0,
        inodes: 0,
    };
    if record.capacity_file_sha256 != file.file_sha256
        || record.epoch != claimed.epoch
        || record.nonce != claimed.member.nonce
    {
        return Err(missing(
            "capacity: the successor's capacity record is not the admitted file's",
        ));
    }
    admit(&record.sample, &zero).map_err(|_| {
        missing("capacity: the successor's claim-time sample does not admit its volume")
    })?;
    if record.sampled_unix_ms > claimed.claimed_unix_ms
        || claimed.claimed_unix_ms > approval.now_unix_ms
    {
        return Err(missing(
            "capacity: the successor's sample is not before its claim, or its claim is in the future",
        ));
    }
    Ok(())
}

/// Decision 41 section 1.6, `s2-c`'s live fact in mode (b): the claimed
/// member is a disposable-v1 writer measured by the admitted file, running
/// the binding's binary. Mode (a) has no successor, so no live fact.
pub(in crate::server) fn s2c_live_fact(
    successor: &Successor,
    binary_sha256: &str,
) -> Result<(), ApiError> {
    let Successor::Claimed(claimed) = successor else {
        return Ok(());
    };
    let member = &claimed.member;
    if member.context.writer_profile != "disposable-v1"
        || member
            .context
            .measurement
            .as_ref()
            .map(|measurement| measurement.capacity_profile_digest.as_str())
            != Some(sha_hex(&claimed.file).as_str())
        || member.binary_sha256 != binary_sha256
    {
        return Err(missing(
            "s2-c: the claimed successor is not a disposable-v1 writer of the admitted file and the binding's binary",
        ));
    }
    Ok(())
}
