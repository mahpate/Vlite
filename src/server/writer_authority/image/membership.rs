//! DD-009 decision 38, producer 1: the per-epoch membership ledger of a
//! disposable writer's attempts, in the authority's coordination store
//! (`dd009-s2-membership.md`).
//!
//! ```text
//! {prefix}writer-attempts/v1/e-<E:020>/members/head.json             the CAS head (by ETag)
//! {prefix}writer-attempts/v1/e-<E:020>/members/<seq:020>.json        a member (create-only)
//! {prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.claim.json    its claim request (create-only)
//! {prefix}writer-attempts/v1/e-<E:020>/members/<nonce>.capacity.json its capacity record (create-only)
//! ```
//!
//! - A start registers its member after its nonce and before its
//!   reservation, its first effect on the image volume, and publishes its
//!   claim request immediately before its one claim CAS. C2c's local
//!   `history/` records are their twins. A claim request is write-ahead: the
//!   CAS may have been sent, and an absent receipt is unresolved.
//! - Decision 41 (P2a): after its restore's release and before its claim
//!   request, a restored attempt publishes its capacity record: its exact
//!   admitted capacity file and one sample of its volume. D9's capacity
//!   readers verify the claimed successor against it.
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
use std::collections::BTreeSet;

use base64::{Engine as _, prelude::BASE64_STANDARD};

pub(in crate::server) use super::history::ClaimRequest;
use super::{
    BaseRef,
    capacity::CapacityFile,
    coordination_name,
    history::{Process, Provenance},
};
use crate::server::{
    cloud_backup::{Cond, ObjectStore, StoreError, lower_hex, sha_hex},
    image_quarantine::{CapacitySample, Context, Evidence, Unknown},
};

pub mod harness;
#[cfg(test)]
mod tests;

pub(in crate::server) const MEMBER_SCHEMA: &str = "vlite.writer-attempt-member/1";
pub(in crate::server) const HEAD_SCHEMA: &str = "vlite.writer-attempt-membership/1";
/// Decision 41 (P2a): a restored attempt's capacity record.
pub(in crate::server) const CLAIM_CAPACITY_SCHEMA: &str = "vlite.writer-image-claim-capacity/1";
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

/// `members/<nonce>.capacity.json` (decision 41, P2a): a restored attempt's
/// admitted capacity file and one sample of its image volume, taken under
/// the volume's ledger lock after the restore's release, published
/// create-only before its claim request. D9's capacity readers verify a
/// successor against it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ClaimCapacity {
    pub schema: String,
    pub epoch: u64,
    pub nonce: String,
    /// The image volume's lifetime ID (C1), as the member names it.
    pub volume: String,
    /// The SHA-256 (lowercase hex) of the admitted capacity file's bytes.
    pub capacity_file_sha256: String,
    /// Those exact bytes, in standard padded base64.
    pub capacity_file: String,
    pub sample: CapacitySample,
    pub sampled_unix_ms: u64,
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

fn unavailable(reason: impl std::fmt::Debug) -> String {
    format!("writer_authority_unavailable: attempt membership {reason:?}")
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Evidence<T> {
    if bytes.len() as u64 > MAX_OBJECT_BYTES {
        return Err(Unknown::Invalid("membership object size"));
    }
    serde_json::from_slice(bytes).map_err(|_| Unknown::Invalid("membership object encoding"))
}

fn encode<T: Serialize>(value: &T) -> Evidence<Vec<u8>> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| Unknown::Invalid("membership object encoding"))?;
    if bytes.len() as u64 > MAX_OBJECT_BYTES {
        return Err(Unknown::Invalid("membership object size"));
    }
    Ok(bytes)
}

fn read_error(error: StoreError) -> Unknown {
    match error {
        StoreError::NotFound | StoreError::TooLarge => Unknown::Invalid("membership linked object"),
        _ => Unknown::Unreadable("membership store"),
    }
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && lower_hex(value.as_bytes())
}

fn valid_member(member: &Member, epoch: u64) -> Evidence<()> {
    if member.schema != MEMBER_SCHEMA
        || member.epoch != epoch
        || member.seq == 0
        || member.seq > MAX_MEMBERS
        || (member.seq == 1) != member.prior.is_none()
        || member.prior.as_ref().is_some_and(|prior| !hex(prior, 64))
        || !hex(&member.nonce, 32)
        || member.operation_id != format!("start-{}", member.nonce)
        || member.child != format!("a-{}", member.nonce)
        || !member.context.valid()
        || member.volume.is_empty()
    {
        return Err(Unknown::Invalid("membership member identity"));
    }
    Ok(())
}

fn same_context(left: &Context, right: &Context) -> bool {
    left.incarnation == right.incarnation
        && left.scope == right.scope
        && left.lineage == right.lineage
        && left.store_prefix == right.store_prefix
}

fn requests(request: &ClaimRequest, member: &Member) -> bool {
    request.schema == super::history::CLAIM_REQUEST_SCHEMA
        && request.operation_id == member.operation_id
        && request.nonce == member.nonce
        && request.epoch == member.epoch
        && request.revision == member.expected.revision
        && request.etag == member.expected.etag
}

/// Decision 41 (P2a): what a capacity record must agree on with its member:
/// its identity, volume and measurement, and the exact admitted file that
/// measurement's digest names, which parses as a capacity file whose limits
/// the sample carries. Returns that file.
fn valid_capacity(record: &ClaimCapacity, member: &Member) -> Evidence<CapacityFile> {
    let identity = Unknown::Invalid("membership capacity record identity");
    let measurement = member
        .context
        .measurement
        .as_ref()
        .ok_or_else(|| identity.clone())?;
    let bytes = BASE64_STANDARD
        .decode(&record.capacity_file)
        .map_err(|_| identity.clone())?;
    if record.schema != CLAIM_CAPACITY_SCHEMA
        || record.epoch != member.epoch
        || record.nonce != member.nonce
        || record.volume != member.volume
        || record.sample.volume != record.volume
        || record.sample.writer_profile != member.context.writer_profile
        || record.sample.measurement.as_ref() != Some(measurement)
        || record.capacity_file_sha256 != measurement.capacity_profile_digest
        || sha_hex(&bytes) != record.capacity_file_sha256
        || record.sampled_unix_ms == 0
    {
        return Err(identity);
    }
    // `parse` bounds the file (`MAX_CAPACITY_FILE_BYTES`).
    let file = CapacityFile::parse(&bytes).map_err(|_| identity.clone())?;
    if file.measurement() != *measurement
        || file.budget_bytes != record.sample.budget
        || file.overhead_bytes != record.sample.overhead
        || file.free_reserve_bytes != record.sample.free_reserve
    {
        return Err(identity);
    }
    Ok(file)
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

    /// `writer-attempts/v1/e-<E:020>/members/<nonce>.capacity.json`.
    pub(in crate::server) fn capacity_name(&self, nonce: &str) -> String {
        self.name(&format!("{nonce}.capacity.json"))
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
        let mut own = Member {
            schema: MEMBER_SCHEMA.into(),
            seq: 1,
            prior: None,
            epoch: self.epoch,
            operation_id: format!("start-{}", draft.nonce),
            child: format!("a-{}", draft.nonce),
            nonce: draft.nonce,
            context: draft.context,
            volume: draft.volume,
            replica: draft.provenance.replica,
            process: draft.provenance.process,
            binary_sha256: draft.provenance.binary_sha256,
            expected: draft.expected,
            registered_unix_ms: draft.registered_unix_ms,
        };
        valid_member(&own, self.epoch).map_err(unavailable)?;
        encode(&own).map_err(unavailable)?;
        for _ in 0..REGISTER_RETRIES {
            let (mut head, etag) = self.read_head().map_err(unavailable)?;
            if head.seal.is_some() {
                return Err(sealed_refusal(self.epoch));
            }
            if head.count == MAX_MEMBERS {
                return Err(unavailable("membership full"));
            }
            let members = self.walk(&head).map_err(unavailable)?;
            if members.iter().any(|member| member.nonce == own.nonce) {
                return Err(unavailable("duplicate membership nonce"));
            }
            if members
                .first()
                .is_some_and(|member| !same_context(&member.context, &own.context))
            {
                return Err(unavailable("membership context"));
            }
            own.seq = head.count + 1;
            own.prior = head.tip.clone();
            let bytes = encode(&own).map_err(unavailable)?;
            let stored = match self
                .store
                .put(&self.member_name(own.seq), &bytes, Cond::Create)
            {
                Ok(_) => bytes.clone(),
                Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                    self.store
                        .get(&self.member_name(own.seq), MAX_OBJECT_BYTES)
                        .map_err(unavailable)?
                        .bytes
                }
                Err(error) => return Err(unavailable(error)),
            };
            let candidate: Member = decode(&stored).map_err(unavailable)?;
            valid_member(&candidate, self.epoch).map_err(unavailable)?;
            if candidate.seq != own.seq
                || candidate.prior != head.tip
                || !same_context(&candidate.context, &own.context)
                || members.iter().any(|member| {
                    member.nonce == candidate.nonce
                        || (member.volume == candidate.volume && member.child == candidate.child)
                })
            {
                return Err(unavailable("unlinked membership identity"));
            }
            head.count = candidate.seq;
            head.tip = Some(sha_hex(&stored));
            let result = self.write_head(&head, etag.as_deref());
            if stored != bytes {
                match result {
                    Ok(_) | Err(StoreError::Conflict | StoreError::Unknown(_)) => continue,
                    Err(error) => return Err(unavailable(error)),
                }
            }
            match result {
                Ok(_) => return Ok(own),
                Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                    let (current, _) = self.read_head().map_err(unavailable)?;
                    if current.count >= own.seq {
                        let linked = self.walk(&current).map_err(unavailable)?;
                        if linked.get((own.seq - 1) as usize) == Some(&own) {
                            return Ok(own);
                        }
                        return Err(unavailable("membership changed"));
                    }
                    if current.seal.is_some() {
                        return Err(sealed_refusal(self.epoch));
                    }
                }
                Err(error) => return Err(unavailable(error)),
            }
        }
        Err(unavailable("membership registration retries exhausted"))
    }

    /// Start side, immediately before the one claim CAS: publishes the claim
    /// request of a member already linked in the chain (create-only,
    /// write-ahead), with exactly the bytes of its local twin. Other bytes
    /// already there are 409 `writer_image_attempt_exists`, as for the local
    /// twin; anything unsettled is 503 `writer_authority_unavailable`.
    pub(in crate::server) fn request_claim(&self, request: &ClaimRequest) -> Result<(), String> {
        let member = self.linked(&request.nonce).map_err(unavailable)?;
        if !requests(request, &member) {
            return Err(unavailable("claim request identity"));
        }
        let bytes = encode(request).map_err(unavailable)?;
        let name = self.claim_name(&request.nonce);
        match self.store.put(&name, &bytes, Cond::Create) {
            Ok(_) => Ok(()),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                let existing = self
                    .store
                    .get(&name, MAX_OBJECT_BYTES)
                    .map_err(unavailable)?;
                if existing.bytes == bytes {
                    Ok(())
                } else {
                    Err(
                        "writer_image_attempt_exists: different membership claim request bytes"
                            .into(),
                    )
                }
            }
            Err(error) => Err(unavailable(error)),
        }
    }

    /// Decision 41 (P2a), start side, after the restore's release and before
    /// the claim request: publishes the capacity record of a member already
    /// linked in the chain, create-only, and confirms it by an exact-bytes
    /// readback whatever the write returned. A record that disagrees with
    /// its member, or a write or readback that cannot be confirmed, is 503
    /// `writer_authority_unavailable`; other bytes already there are 409
    /// `writer_image_attempt_exists`. Each refuses before the claim request,
    /// so no CAS is sent.
    pub(in crate::server) fn publish_capacity(&self, record: &ClaimCapacity) -> Result<(), String> {
        let member = self.linked(&record.nonce).map_err(unavailable)?;
        valid_capacity(record, &member).map_err(unavailable)?;
        let bytes = encode(record).map_err(unavailable)?;
        let name = self.capacity_name(&record.nonce);
        match self.store.put(&name, &bytes, Cond::Create) {
            Ok(_) | Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
            Err(error) => return Err(unavailable(error)),
        }
        match self.store.get(&name, MAX_OBJECT_BYTES) {
            Ok(blob) if blob.bytes == bytes => Ok(()),
            Ok(_) | Err(StoreError::TooLarge) => Err(
                "writer_image_attempt_exists: different membership capacity record bytes".into(),
            ),
            Err(error) => Err(unavailable(error)),
        }
    }

    /// Decision 41 (P2a), D9 side: the capacity record `member` published,
    /// decoded strictly and verified against that member, read afresh;
    /// `None` while none was published.
    pub(in crate::server) fn capacity(&self, member: &Member) -> Evidence<Option<ClaimCapacity>> {
        Ok(self.capacity_with_file(member)?.map(|(record, _)| record))
    }

    pub(in crate::server) fn capacity_with_file(
        &self,
        member: &Member,
    ) -> Evidence<Option<(ClaimCapacity, CapacityFile)>> {
        let blob = match self
            .store
            .get(&self.capacity_name(&member.nonce), MAX_OBJECT_BYTES)
        {
            Ok(blob) => blob,
            Err(StoreError::NotFound) => return Ok(None),
            Err(error) => return Err(read_error(error)),
        };
        let record: ClaimCapacity = decode(&blob.bytes)?;
        let file = valid_capacity(&record, member)?;
        Ok(Some((record, file)))
    }

    /// The retiring operation's seal on its retired epoch, after
    /// `ownership` accepts it: terminal, and idempotent for the same
    /// operation at no higher fence. Another operation's seal is `Changed`.
    pub(in crate::server) fn seal(
        &self,
        seal: Seal,
        ownership: &dyn MembershipOwnership,
    ) -> Evidence<SealedRoster> {
        ownership.check(&seal)?;
        if self.epoch.checked_add(1) != Some(seal.successor_epoch) {
            return Err(Unknown::Invalid("membership successor epoch"));
        }
        for _ in 0..REGISTER_RETRIES {
            let (mut head, etag) = self.read_head()?;
            if let Some(existing) = &head.seal {
                if existing.operation_id != seal.operation_id
                    || existing.transfer_digest != seal.transfer_digest
                    || existing.successor_epoch != seal.successor_epoch
                    || existing.fence > seal.fence
                    || existing.lifecycle_generation > seal.lifecycle_generation
                {
                    return Err(Unknown::Changed);
                }
                return self.sealed();
            }
            head.seal = Some(seal.clone());
            ownership.check(&seal)?;
            match self.write_head(&head, etag.as_deref()) {
                Ok(_) => return self.sealed(),
                Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
                Err(error) => return Err(read_error(error)),
            }
        }
        // A final read also settles a successful last CAS whose reply was lost.
        let (head, _) = self.read_head()?;
        if let Some(existing) = &head.seal
            && existing.operation_id == seal.operation_id
            && existing.transfer_digest == seal.transfer_digest
            && existing.successor_epoch == seal.successor_epoch
            && existing.fence <= seal.fence
            && existing.lifecycle_generation <= seal.lifecycle_generation
        {
            return self.sealed();
        }
        Err(Unknown::Changed)
    }

    /// The sealed roster, every member verified against the sealed chain;
    /// `Missing` until the epoch is sealed.
    pub(in crate::server) fn sealed(&self) -> Evidence<SealedRoster> {
        let (head, etag) = self.read_head()?;
        let seal = head
            .seal
            .clone()
            .ok_or(Unknown::Missing("membership not sealed"))?;
        let members = self.walk(&head)?;
        Ok(SealedRoster {
            epoch: self.epoch,
            seal,
            revision: etag.ok_or(Unknown::Invalid("membership sealed head"))?,
            inventory: head.tip.unwrap_or_else(|| sha_hex(b"")),
            members,
        })
    }

    /// The exact resolver: the member of `roster` with `nonce`, read only
    /// from immutable objects the sealed chain names, so it survives restarts.
    pub(in crate::server) fn member(&self, roster: &SealedRoster, nonce: &str) -> Evidence<Member> {
        let index = roster
            .members
            .iter()
            .position(|member| member.nonce == nonce)
            .ok_or(Unknown::Missing("membership nonce"))?;
        let expected = &roster.members[index];
        if roster.epoch != self.epoch || expected.seq != index as u64 + 1 {
            return Err(Unknown::Invalid("membership roster identity"));
        }
        let digest = match roster.members.get(index + 1) {
            Some(next) => next
                .prior
                .as_deref()
                .ok_or(Unknown::Invalid("membership roster prior"))?,
            None => &roster.inventory,
        };
        let blob = self
            .store
            .get(&self.member_name(expected.seq), MAX_OBJECT_BYTES)
            .map_err(read_error)?;
        let member: Member = decode(&blob.bytes)?;
        valid_member(&member, self.epoch)?;
        if sha_hex(&blob.bytes) != digest || member != *expected {
            return Err(Unknown::Invalid("membership member digest"));
        }
        Ok(member)
    }

    /// Lane S: the linked member with `nonce`, found by walking the current
    /// chain from its tip (open or sealed; no seal needed), and its claim
    /// request when one was published. The chain only grows.
    pub(in crate::server) fn lookup(
        &self,
        nonce: &str,
    ) -> Evidence<(Member, Option<ClaimRequest>)> {
        let member = self.linked(nonce)?;
        let claim = match self.store.get(&self.claim_name(nonce), MAX_OBJECT_BYTES) {
            Ok(blob) => {
                let request = decode(&blob.bytes)?;
                if !requests(&request, &member) {
                    return Err(Unknown::Invalid("membership claim request identity"));
                }
                Some(request)
            }
            Err(StoreError::NotFound) => None,
            Err(error) => return Err(read_error(error)),
        };
        Ok((member, claim))
    }

    fn linked(&self, nonce: &str) -> Evidence<Member> {
        let (head, _) = self.read_head()?;
        self.walk(&head)?
            .into_iter()
            .find(|member| member.nonce == nonce)
            .ok_or(Unknown::Missing("membership nonce"))
    }

    fn read_head(&self) -> Evidence<(Head, Option<String>)> {
        let blob = match self.store.get(&self.head_name(), MAX_OBJECT_BYTES) {
            Ok(blob) => blob,
            Err(StoreError::NotFound) => {
                return Ok((
                    Head {
                        schema: HEAD_SCHEMA.into(),
                        epoch: self.epoch,
                        tip: None,
                        count: 0,
                        seal: None,
                    },
                    None,
                ));
            }
            Err(error) => return Err(read_error(error)),
        };
        let head: Head = decode(&blob.bytes)?;
        if head.schema != HEAD_SCHEMA
            || head.epoch != self.epoch
            || head.count > MAX_MEMBERS
            || (head.count == 0) != head.tip.is_none()
            || head.tip.as_ref().is_some_and(|tip| !hex(tip, 64))
            || head
                .seal
                .as_ref()
                .is_some_and(|seal| self.epoch.checked_add(1) != Some(seal.successor_epoch))
            || blob.etag.is_empty()
        {
            return Err(Unknown::Invalid("membership head"));
        }
        Ok((head, Some(blob.etag)))
    }

    fn write_head(&self, head: &Head, etag: Option<&str>) -> Result<String, StoreError> {
        let bytes = encode(head).map_err(|reason| StoreError::Failed(format!("{reason:?}")))?;
        let condition = match etag {
            Some(etag) => Cond::Match(etag),
            None => Cond::Create,
        };
        self.store.put(&self.head_name(), &bytes, condition)
    }

    fn walk(&self, head: &Head) -> Evidence<Vec<Member>> {
        let mut members = Vec::<Member>::new();
        let mut digest = head.tip.clone();
        let mut nonces = BTreeSet::new();
        let mut roots = BTreeSet::new();
        for seq in (1..=head.count).rev() {
            let blob = self
                .store
                .get(&self.member_name(seq), MAX_OBJECT_BYTES)
                .map_err(read_error)?;
            let member: Member = decode(&blob.bytes)?;
            valid_member(&member, self.epoch)?;
            if member.seq != seq
                || Some(sha_hex(&blob.bytes)) != digest
                || !nonces.insert(member.nonce.clone())
                || !roots.insert((member.volume.clone(), member.child.clone()))
                || members
                    .first()
                    .is_some_and(|next| !same_context(&next.context, &member.context))
            {
                return Err(Unknown::Invalid("membership chain"));
            }
            digest = member.prior.clone();
            members.push(member);
        }
        if digest.is_some() {
            return Err(Unknown::Invalid("membership genesis"));
        }
        members.reverse();
        Ok(members)
    }
}
