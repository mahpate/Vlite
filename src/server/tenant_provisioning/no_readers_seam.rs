//! DD-009 E7: the frozen B→K seam (an item-0 amendment, owned by I).
//!
//! K3 reaches a seeded-ABSENT authority through
//! `ClosurePort::verify_no_readers_authorization(bytes, verified, plan)`,
//! which K's backend implements. On every such call the backend asks B's
//! [`NoReadersAuthorizer`], and B hands it one [`VerifiedNoReaders`]:
//! WP-B1's per-call `VerifiedSeedAbsent` together with that call's
//! suffix-live `VerifiedCampaignC4`. K projects K3's `AuthorizedAbsent`
//! from it. Nothing here is cached across calls.
//!
//! - **K's side** (packet K, in `reader_apply/closure/production.rs`):
//!   `Backend::with_no_readers(self, Arc<dyn NoReadersAuthorizer>) ->
//!   Backend`. Without an authorizer the ABSENT branch stays
//!   `Unavailable`. With one, it requires the plan's authority to be
//!   `NoReadersAuthorization(expected)`, calls [`NoReadersAuthorizer::authorize`],
//!   requires [`VerifiedNoReaders::authorization`] to equal `expected`
//!   exactly, and returns `AuthorizedAbsent { target_sha256:
//!   verified.binding().target_sha256, configuration_sha256:
//!   proof.configuration_sha256() }`. The target hash always comes from
//!   K1, never from the seed archive (WP-B1's two hash domains).
//! - **B's side** (packet B): the only production constructor is
//!   `VerifiedNoReaders::new(seed: VerifiedSeedAbsent, c4:
//!   VerifiedCampaignC4)`, which B adds here once WP-B1 is in its base. B
//!   calls it only after this call's WP-B1 `verify_no_readers_authorization`
//!   and `Operations::verify_campaign_c4` (suffix-live stage) both
//!   succeed, and after checking that the C4 proof's `seed_authorization`
//!   binds the same authorization bytes. See `dd009-e7-scope.md`, section 3.
#![allow(dead_code)]

use super::no_reader_sources::VerifiedCampaignC4;
use crate::server::reader_apply::{
    closure::{ClosureError, ObjectRef, Plan},
    enrollment::VerifiedEnrollment,
};

/// One K3 call's verified seeded-ABSENT evidence. Private and
/// invocation-scoped: no serde, no `Clone` and no `Default`.
#[derive(Debug)]
pub(in crate::server) struct VerifiedNoReaders {
    authorization: ObjectRef,
    configuration_sha256: String,
    c4: VerifiedCampaignC4,
}

impl VerifiedNoReaders {
    pub(in crate::server::tenant_provisioning) fn new(
        seed: super::seed::no_readers_authorization::VerifiedSeedAbsent,
        c4: VerifiedCampaignC4,
    ) -> Self {
        Self {
            authorization: seed.reference().clone(),
            configuration_sha256: seed.configuration_sha256().to_owned(),
            c4,
        }
    }

    /// WP-B1's final authorization, as recomputed from the observed bytes
    /// and ETag. K requires it to equal the plan's authority object.
    pub(in crate::server) fn authorization(&self) -> &ObjectRef {
        &self.authorization
    }

    /// The ABSENT reader-policy digest: SHA-256 of WP-B1's canonical
    /// Approval, never `SeedConfig`'s digest or an inventory revision.
    pub(in crate::server) fn configuration_sha256(&self) -> &str {
        &self.configuration_sha256
    }

    /// This call's verified suffix-live C4.
    pub(in crate::server) fn c4(&self) -> &VerifiedCampaignC4 {
        &self.c4
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(
        authorization: ObjectRef,
        configuration_sha256: String,
        c4: VerifiedCampaignC4,
    ) -> Self {
        Self {
            authorization,
            configuration_sha256,
            c4,
        }
    }
}

/// B's per-call ABSENT producer, which K's backend calls inside
/// `ClosurePort::verify_no_readers_authorization`.
///
/// `bytes` are the exact authorization bytes K3 just read and checked
/// against the plan's authority object (its digest and ETag). B re-reads
/// its own sources on every call: custody, the route history, WP-B1's
/// chain and C4. Any error keeps custody held (K3 refuses): a pending or
/// unsupported source is `Unavailable`, an observed change is `Changed`,
/// and a refusal is `Invalid`.
pub(in crate::server) trait NoReadersAuthorizer: Send + Sync {
    fn authorize(
        &self,
        bytes: &[u8],
        verified: &VerifiedEnrollment,
        plan: &Plan,
    ) -> Result<VerifiedNoReaders, ClosureError>;
}

// K's backend holds the authorizer as `Arc<dyn NoReadersAuthorizer>`.
const _: fn(std::sync::Arc<dyn NoReadersAuthorizer>) = |_| {};
