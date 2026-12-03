//! DD-009 S2 -> S3 handoff: the identity of one writer startup attempt, as
//! the S3 archive admission consumes it.
//!
//! S2 (`writer_authority.rs`) maps its prepared image and claim onto this
//! type; S3 never synthesizes a field. E is the epoch of the validated
//! authority observation the claim was made against, never the journal
//! fence or generation, control-state generation A or a local counter, and
//! the attempt nonce is S2's fresh 128-bit startup nonce. See the "DD-009
//! frozen identity and ordering contract" in the provisioning PRD.
#![cfg_attr(not(test), allow(dead_code))]

#[cfg(any(test, feature = "ha-fault-barriers"))]
use super::super::writer_authority::barrier::Site;
use super::super::{
    authority::Claim,
    cloud_backup::{Target, is_sha256, lower_hex},
};
use super::first_head::MAX_SAFE_INTEGER;

/// S2's opaque 128-bit startup attempt nonce: its 16 fresh random bytes.
/// All zeroes is never a nonce.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct AttemptNonce([u8; 16]);

impl AttemptNonce {
    pub(crate) fn new(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    pub(crate) fn hex(&self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// All zeroes, which is never a nonce.
    pub(crate) fn is_zero(&self) -> bool {
        self.0 == [0; 16]
    }
}

impl std::fmt::Debug for AttemptNonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AttemptNonce({})", self.hex())
    }
}

/// One startup attempt of a DD-009 disposable writer. Every field is
/// required, and `check` refuses an identity that is malformed or does not
/// name the claim it is installed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AttemptIdentity {
    /// Installation and tenant scope, as in the authority record.
    pub installation_id: String,
    pub scope_id: String,
    /// The authority lineage: 16 lowercase hexadecimal characters.
    pub lineage: String,
    /// The authority target the claim was made on.
    pub target: Target,
    /// E: the epoch of the validated authority observation.
    pub epoch: u64,
    /// The claim's writer ID: 32 lowercase hexadecimal characters.
    pub writer_id: String,
    pub attempt: AttemptNonce,
}

impl AttemptIdentity {
    /// Refuses a malformed identity, or one that does not name `claim`: the
    /// claim's epoch is E and its writer ID is the attempt's writer.
    pub(crate) fn check(&self, claim: &Claim) -> Result<(), String> {
        let id = |id: &str| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let hex = |value: &str, len: usize| value.len() == len && lower_hex(value.as_bytes());
        if !id(&self.installation_id)
            || !id(&self.scope_id)
            || !hex(&self.lineage, 16)
            || !hex(&self.writer_id, 32)
            || self.epoch == 0
            || self.attempt.0 == [0; 16]
            || self.target.validate().is_err()
        {
            return Err("internal_error: the DD-009 writer attempt identity is malformed".into());
        }
        if claim.epoch != self.epoch || claim.writer_id != self.writer_id {
            return Err(
                "internal_error: the DD-009 writer attempt identity does not name this claim"
                    .into(),
            );
        }
        Ok(())
    }

    /// DD-009 D-S8-1: where this attempt reaches a fault barrier, the barrier
    /// event identity of the S2 interface (section 7): the tenant scope, the
    /// startup nonce in hex and E, with the request id of a request-scoped
    /// barrier.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(in crate::server) fn barrier_site(&self, request: Option<String>) -> Site {
        Site {
            tenant: self.scope_id.clone(),
            attempt: self.attempt.hex(),
            epoch: self.epoch,
            request,
        }
    }
}

/// DD-009 CR-S4-1a (I-4): the two claim facts S2 hands over beside the
/// attempt's identity, which its first-head receipt binds (CR-S4-1b I-5).
/// S3 derives neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ClaimLinkage {
    /// SHA-256 of the exact claim receipt bytes S2 publishes as
    /// `claim.json` (I-1): 64 lowercase hexadecimal characters.
    pub claim_receipt_sha256: String,
    /// The writer's memory-binding generation
    /// (`Bindings::binding_generation`): 0 for none, and never above
    /// 2^53 - 1.
    pub memory_binding_generation: u64,
}

impl ClaimLinkage {
    /// Refuses a malformed linkage.
    pub(crate) fn check(&self) -> Result<(), String> {
        if !is_sha256(&self.claim_receipt_sha256)
            || self.memory_binding_generation > MAX_SAFE_INTEGER
        {
            return Err("internal_error: the DD-009 claim linkage is malformed".into());
        }
        Ok(())
    }
}
