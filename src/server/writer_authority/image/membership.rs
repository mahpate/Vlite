//! DD-009 decision 38, producer 1: the per-epoch membership ledger of a
//! disposable writer's attempts, in the authority's coordination store
//! (`dd009-s2-membership.md`).
//!
//! ```text
//! {prefix}writer-attempts/v1/e-<E:020>/members/head.json             the CAS head (by ETag)
//! {prefix}writer-attempts/v1/e-<E:020>/members/<seq:020>.json        a member (create-only)
//! {prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json    its claim request (create-only)
//! ```
//!
//! - A start registers its member after its nonce and before its
//!   reservation, its first effect on the image volume, and publishes its
//!   claim request immediately before its one claim CAS. C2c's local
//!   `history/` records are their twins. A claim request is write-ahead: the
//!   CAS may have been sent, and an absent receipt is unresolved.
//! - A member is named by its place in the chain and links its
//!   predecessor's SHA-256. Every registration and the seal advance the same
//!   head by its ETag, so the head's `count` and `tip` name the chain. A
//!   member object past the head's `count` is not a member: the next
//!   registration links it first, unless the head is sealed.
//! - The seal is a closure token on that head. A member either was linked
//!   before the seal, and is in the sealed chain, or its start refuses
//!   (409 `writer_image_membership_sealed`) before any effect. The sealed
//!   chain, walked from its tip, is the roster: nothing is listed.
//! - The operation that retired epoch E seals E's membership, after T and
//!   bound to it. A live epoch is never sealed. [`Membership::lookup`] reads
//!   one member of an open or sealed epoch by its nonce (lane S).
//!
//! Scaffold (decision 38 item 3c): the types, names and signatures are
//! frozen, and every method refuses with no effect. No start calls it yet.
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

pub(in crate::server) use super::history::ClaimRequest;
use super::{
    BaseRef, coordination_name,
    history::{Process, Provenance},
};
use crate::server::{
    cloud_backup::ObjectStore,
    image_quarantine::{Context, Evidence, Unknown},
};

#[cfg(test)]
mod tests;

pub(in crate::server) const MEMBER_SCHEMA: &str = "vlite.writer-attempt-member/1";
pub(in crate::server) const HEAD_SCHEMA: &str = "vlite.writer-attempt-membership/1";
/// An epoch's membership directory, beside its `claim.json`.
pub(in crate::server) const MEMBERS: &str = "members";
/// The most members one epoch's chain holds; every walk is bounded by it.
/// A registration on a full chain refuses (503).
pub(in crate::server) const MAX_MEMBERS: u64 = 4096;
/// The head conflicts one registration retries before it refuses (503).
pub(in crate::server) const REGISTER_RETRIES: usize = 8;
/// The most bytes of one head, member or claim request.
pub(in crate::server) const MAX_OBJECT_BYTES: u64 = 64 * 1024;
/// A start in a sealed epoch: 409, before the attempt's first effect.
pub(in crate::server) const SEALED: &str = "writer_image_membership_sealed";

/// What a start observed of the authority before it registered: its claim
/// CAS conditions on `revision` and `etag`, and it restores `base`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Expected {
    pub revision: String,
    pub etag: String,
    pub base: BaseRef,
}

/// `members/<seq:020>.json`: one attempt of epoch E, registered before its
/// reservation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Member {
    pub schema: String,
    /// Dense from 1: its place in the epoch's chain and its object name.
    pub seq: u64,
    /// The SHA-256 (lowercase hex) of the previous member's exact bytes;
    /// `None` at seq 1.
    pub prior: Option<String>,
    pub epoch: u64,
    pub nonce: String,
    /// `start-<nonce>`.
    pub operation_id: String,
    /// `a-<nonce>`.
    pub child: String,
    /// S6's context, with the measurement.
    pub context: Context,
    /// The image volume's lifetime ID (C1).
    pub volume: String,
    /// A diagnostic only, never decisive alone (C2c amendment 1).
    pub replica: Option<String>,
    pub process: Process,
    pub binary_sha256: String,
    pub expected: Expected,
    pub registered_unix_ms: u64,
}

/// What a start supplies. The ledger assigns `schema`, `seq`, `prior`,
/// `epoch`, `operation_id` and `child`, and copies the provenance flat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct MemberDraft {
    pub nonce: String,
    pub context: Context,
    pub volume: String,
    pub provenance: Provenance,
    pub expected: Expected,
    pub registered_unix_ms: u64,
}

/// `members/head.json`. Absent, the membership is empty and open. `tip` is
/// the SHA-256 of member `count`'s exact bytes (`None` while `count` is 0).
/// Once `seal` is set the head is terminal and never rewritten.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Head {
    pub schema: String,
    pub epoch: u64,
    pub tip: Option<String>,
    pub count: u64,
    pub seal: Option<Seal>,
}

/// The closure token, written once on epoch E's head by the operation that
/// retired E (its `Lifecycle`'s operation, generation, fence, transfer
/// digest and successor).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Seal {
    pub operation_id: String,
    pub lifecycle_generation: u64,
    pub fence: u64,
    pub transfer_digest: String,
    /// E+1: the authority's epoch after T.
    pub successor_epoch: u64,
    pub sealed_unix_ms: u64,
}

/// A sealed epoch's roster: every member in seq order, verified against the
/// sealed chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct SealedRoster {
    pub epoch: u64,
    pub seal: Seal,
    /// The sealed head's native ETag, compared by equality only (D7).
    pub revision: String,
    /// The sealed tip (lowercase hex); SHA-256 of zero bytes when empty.
    pub inventory: String,
    pub members: Vec<Member>,
}

/// The sealing operation's custody check (amendment 3), as
/// `RecordOwnership` checks a `Lifecycle`: the caller is the seal's
/// operation's current owner at its fence and generation.
pub(in crate::server) trait MembershipOwnership {
    fn check(&self, seal: &Seal) -> Evidence<()>;
}

/// 409 `writer_image_membership_sealed`: epoch `epoch` was retired and its
/// membership sealed, so a start of it refuses before its first effect.
pub(in crate::server) fn sealed_refusal(epoch: u64) -> String {
    format!(
        "{SEALED}: the attempt membership of writer epoch {epoch} is sealed: that epoch was retired, so this start makes no attempt"
    )
}

/// One epoch's membership in the coordination store under `prefix`.
pub(in crate::server) struct Membership<'a> {
    store: &'a dyn ObjectStore,
    prefix: String,
    epoch: u64,
}

const UNWIRED: &str = "the attempt membership ledger is not wired yet (membership unwired)";

fn unwired() -> String {
    format!("writer_authority_unavailable: {UNWIRED}")
}

impl<'a> Membership<'a> {
    /// The membership of `epoch` (at least 1) under the coordination
    /// `prefix` (empty, or ending in `/`, as `coordination_name` takes it).
    pub(in crate::server) fn open(
        store: &'a dyn ObjectStore,
        prefix: &str,
        epoch: u64,
    ) -> Result<Self, String> {
        if epoch == 0 || (!prefix.is_empty() && !prefix.ends_with('/')) {
            return Err("internal_error: an attempt membership needs an epoch and a prefix".into());
        }
        Ok(Self {
            store,
            prefix: prefix.to_owned(),
            epoch,
        })
    }

    pub(in crate::server) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// `writer-attempts/v1/e-<E:020>/members/head.json`.
    pub(in crate::server) fn head_name(&self) -> String {
        self.name("head.json")
    }

    /// `writer-attempts/v1/e-<E:020>/members/<seq:020>.json`.
    pub(in crate::server) fn member_name(&self, seq: u64) -> String {
        self.name(&format!("{seq:020}.json"))
    }

    /// `writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json`.
    pub(in crate::server) fn claim_name(&self, nonce: &str) -> String {
        self.name(&format!("{nonce}.claim.json"))
    }

    fn name(&self, leaf: &str) -> String {
        coordination_name(&self.prefix, self.epoch, &format!("{MEMBERS}/{leaf}"))
    }

    /// Start side, after the nonce and before the reservation: appends this
    /// attempt to the epoch's chain and returns it as linked. A sealed head
    /// is 409 `writer_image_membership_sealed` ([`sealed_refusal`]); a full
    /// chain, exhausted retries or anything else unsettled is 503
    /// `writer_authority_unavailable`. Either refuses before the attempt's
    /// first effect.
    pub(in crate::server) fn register(&self, draft: MemberDraft) -> Result<Member, String> {
        let _ = draft;
        Err(unwired())
    }

    /// Start side, immediately before the one claim CAS: publishes the claim
    /// request of a member already linked in the chain (create-only,
    /// write-ahead), with exactly the bytes of its local twin. Other bytes
    /// already there are 409 `writer_image_attempt_exists`, as for the local
    /// twin; anything unsettled is 503 `writer_authority_unavailable`.
    pub(in crate::server) fn request_claim(&self, request: &ClaimRequest) -> Result<(), String> {
        let _ = request;
        Err(unwired())
    }

    /// The retiring operation's seal on its retired epoch, after
    /// `ownership` accepts it: terminal, and idempotent for the same
    /// operation at no higher fence. Another operation's seal is `Changed`.
    pub(in crate::server) fn seal(
        &self,
        seal: Seal,
        ownership: &dyn MembershipOwnership,
    ) -> Evidence<SealedRoster> {
        let _ = (seal, ownership);
        Err(Unknown::Missing(UNWIRED))
    }

    /// The sealed roster, every member verified against the sealed chain;
    /// `Missing` until the epoch is sealed.
    pub(in crate::server) fn sealed(&self) -> Evidence<SealedRoster> {
        Err(Unknown::Missing(UNWIRED))
    }

    /// The exact resolver: the member of `roster` with `nonce`, read only
    /// from immutable objects the sealed chain names, so it survives restarts.
    pub(in crate::server) fn member(&self, roster: &SealedRoster, nonce: &str) -> Evidence<Member> {
        let _ = (roster, nonce);
        Err(Unknown::Missing(UNWIRED))
    }

    /// Lane S: the linked member with `nonce`, found by walking the current
    /// chain from its tip (open or sealed; no seal needed), and its claim
    /// request when one was published. The chain only grows.
    pub(in crate::server) fn lookup(
        &self,
        nonce: &str,
    ) -> Evidence<(Member, Option<ClaimRequest>)> {
        let _ = nonce;
        Err(Unknown::Missing(UNWIRED))
    }
}
