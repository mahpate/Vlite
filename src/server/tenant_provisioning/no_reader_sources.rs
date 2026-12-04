//! DD-009 E7, packet B (WP-B4): the trusted live sources of decision
//! 32(b)'s seeded-ABSENT evidence.
//!
//! [`NoReaderSources`] is `no_readers::Sources` for one suffix-owned
//! transfer. Packet B fills in:
//! - **Custody**, read live before and after every inventory call: the
//!   journal and high-water owner, the slot, the target, L and
//!   cancellation. A cached `SuffixOwned` is not enough.
//! - **Operation objects**: every raw one is authenticated through its
//!   retained type and name and `Operations::load`, unknown ancillary
//!   records refuse, and a same-tenant Create is detected.
//! - **Route history**, delegated to packet R
//!   (`Objects::no_reader_route_history`).
//!
//! `Operations::no_reader_domain` resolves the trusted scan scopes from
//! the operations store and the transfer's authority target, never from a
//! request. WP-B3's `reload` and `persist` run over them. Their output is
//! inventory evidence, never C1 or C4 (ruling 6: B never treats B3's
//! inventory as C4, and refuses any other RG, tenant or identity). WP-B1's
//! approval and verifier are consumed, never redesigned.
//!
//! **C4** (decision 35). B's input is two harness packets retained
//! create-only in the protected evidence container (report `879c99a7`
//! section 4.2):
//! - `vlite.s8-c4-foundation/1` at the checkpoint;
//! - `vlite.s8-c4-live/1` before each producer call, bound to that call's
//!   [`C4Stage`].
//!
//! Their predicate is `no-legitimate-unretained-reader/1`. There is no
//! signature envelope: authenticity in v1 is that protected retention.
//!
//! The product makes no ARM call. On every producer call,
//! `Operations::verify_campaign_c4`:
//! - verifies both packets: canonical bytes, raw and tagged digests, the
//!   live binding against the foundation's, the stage against what B
//!   derives from trusted context, freshness, and single use (journaled);
//! - re-checks itself the custody, the route history, WP-B1 and the B3
//!   reload.
//!
//! Its [`VerifiedCampaignC4`] is private and invocation-scoped. Unknown or
//! incomplete evidence stays Pending; a product-path witness refuses
//! `c4_reader_capable_credential`.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): construction and verification
//! refuse `Unsupported` until packet B implements them.
#![allow(dead_code)]

use super::*;
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::qualification::{
        ArtifactRef, CampaignBinding, TaggedDigest,
    },
    reader_apply::no_readers,
};

/// The C4 foundation packet's schema (decision 35(e)).
pub(in crate::server) const C4_FOUNDATION_SCHEMA: &str = "vlite.s8-c4-foundation/1";
/// The C4 live packet's schema (decision 35(e)).
pub(in crate::server) const C4_LIVE_SCHEMA: &str = "vlite.s8-c4-live/1";
/// The C4 predicate (decision 35(a) and (c)).
pub(in crate::server) const C4_PREDICATE: &str = "no-legitimate-unretained-reader/1";

/// The stage one live packet binds (report section 4.2, `LiveStage`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(in crate::server) enum C4Stage {
    /// D9's publication, before any reservation: the seed's intent and
    /// receipt.
    SeedPreflight {
        seed_intent: ArtifactRef,
        seed_receipt: ArtifactRef,
    },
    /// A suffix producer call.
    SuffixLive(Box<SuffixLiveStage>),
}

/// A suffix producer call's stage: the operation, attempt, fence and
/// reservation, the custody read before and after, and the route history.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixLiveStage {
    pub operation_id: String,
    pub attempt_id: String,
    pub fence: u64,
    pub reservation: ArtifactRef,
    pub custody_before: ArtifactRef,
    pub custody_after: ArtifactRef,
    pub route_history: ArtifactRef,
}

/// The stage B expects, from trusted context, never from a packet.
pub(in crate::server) enum C4Expected<'a> {
    /// D9's publication: the tenant's WP-B1 seed-origin chain in the
    /// target's coordination store `coordination`.
    SeedPreflight { coordination: &'a dyn ObjectStore },
    /// A suffix producer call: B's own live sources for the suffix-owned
    /// transfer.
    SuffixLive { sources: &'a NoReaderSources<'a> },
}

/// B's verified C4 for one producer call (decision 35(e)). Private and
/// invocation-scoped: no serde, no `Clone`, no `Default`, and only
/// `Operations::verify_campaign_c4` makes one outside tests.
#[derive(Debug)]
pub(in crate::server) struct VerifiedCampaignC4 {
    foundation_digest: TaggedDigest,
    binding_digest: TaggedDigest,
    live_digest: TaggedDigest,
    seed_authorization: ArtifactRef,
    stage: C4Stage,
}

impl VerifiedCampaignC4 {
    /// The foundation's digest, which a D9 candidate binds.
    pub(in crate::server) fn foundation_digest(&self) -> &TaggedDigest {
        &self.foundation_digest
    }

    /// The campaign binding's digest, which a D9 candidate binds.
    pub(in crate::server) fn binding_digest(&self) -> &TaggedDigest {
        &self.binding_digest
    }

    /// This call's live packet's digest.
    pub(in crate::server) fn live_digest(&self) -> &TaggedDigest {
        &self.live_digest
    }

    /// The WP-B1 seed authorization the foundation retains, which a D9
    /// candidate's `wp_b1` names.
    pub(in crate::server) fn seed_authorization(&self) -> &ArtifactRef {
        &self.seed_authorization
    }

    /// The stage this call's live packet bound, as B verified it.
    pub(in crate::server) fn stage(&self) -> &C4Stage {
        &self.stage
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(
        foundation_digest: TaggedDigest,
        binding_digest: TaggedDigest,
        live_digest: TaggedDigest,
        seed_authorization: ArtifactRef,
        stage: C4Stage,
    ) -> Self {
        Self {
            foundation_digest,
            binding_digest,
            live_digest,
            seed_authorization,
            stage,
        }
    }
}

fn unwired() -> no_readers::Outcome {
    no_readers::Outcome::Unsupported {
        reason:
            "DD-009 E7 packet B (WP-B4): the trusted no-readers sources are not implemented yet"
                .into(),
    }
}

/// `no_readers::Sources` for one suffix-owned transfer (packet B).
pub(in crate::server) struct NoReaderSources<'a> {
    ops: &'a Operations,
    objects: &'a Objects,
    intent: &'a Intent,
    owned: &'a SuffixOwned,
}

/// Every method refuses `Unsupported` (the trait's defaults) until packet B
/// implements it.
impl no_readers::Sources for NoReaderSources<'_> {}

impl Operations {
    /// B's sources (frozen by item 0): the trusted live sources of the
    /// transfer `intent`, whose suffix `owned` holds, over these
    /// operations and the control state `objects`. Refuses until packet B
    /// implements it.
    pub(in crate::server) fn no_reader_sources<'a>(
        &'a self,
        objects: &'a Objects,
        intent: &'a Intent,
        owned: &'a SuffixOwned,
    ) -> no_readers::Result<NoReaderSources<'a>> {
        let _ = (objects, intent, owned);
        Err(unwired())
    }

    /// B's trusted domain (frozen by item 0): WP-B3's scan domain for the
    /// transfer `intent`. The authority scope comes from its target binding
    /// in `coordination` (the target's connected coordination store), and
    /// the operation root from these operations. Refuses until packet B
    /// implements it.
    pub(in crate::server) fn no_reader_domain<'a>(
        &'a self,
        coordination: &'a dyn ObjectStore,
        intent: &Intent,
    ) -> no_readers::Result<no_readers::Domain<'a>> {
        let _ = (coordination, intent);
        Err(unwired())
    }

    /// B's C4 verifier (frozen by item 0; decision 35(e)), on every
    /// producer call. It reads the `foundation` and `live` packets from
    /// the protected `evidence` store and verifies them against `binding`
    /// and the stage B derives from `expected`. Refuses until packet B
    /// implements it.
    pub(in crate::server) fn verify_campaign_c4(
        &self,
        evidence: &dyn ObjectStore,
        binding: &CampaignBinding,
        foundation: &ArtifactRef,
        live: &ArtifactRef,
        expected: C4Expected<'_>,
    ) -> no_readers::Result<VerifiedCampaignC4> {
        let _ = (evidence, binding, foundation, live, expected);
        Err(unwired())
    }
}

#[cfg(test)]
#[path = "no_reader_sources_tests.rs"]
mod tests;
