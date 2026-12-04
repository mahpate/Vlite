//! DD-009 E7, packet R: the control state's transfer provenance and
//! resource fence for the suffix.
//!
//! - **Provenance.** Packet R retains a bounded, authenticated chain from a
//!   tenant's unrouted reservation preimage to its E4 publications.
//!   - Reserved lifecycle state gains an optional transfer-provenance
//!     reference, omitted for legacy records.
//!   - Its head moves in the same control-state compare-and-swap as the
//!     reservation or the route publication.
//!   - The immutable records are content-addressed: each binds its exact
//!     prior link, the request, operation and L, the preimage or route,
//!     and the receipt.
//!   - A record is written and read back before its head is installed, so
//!     an orphan confers no authority.
//! - **Fence.** Every acting transfer route write uses the version it read
//!   before its last owner check. Takeover retires that version.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): the history accessor refuses
//! `Unsupported` until packet R implements it. It never reconstructs
//! history from the current snapshot.
#![allow(dead_code)]

use super::*;
use crate::server::reader_apply::no_readers;

impl Objects {
    /// R's route history (frozen by item 0), for decision 32(b)'s C2/C3
    /// (WP-B4).
    /// - It is the authenticated, complete publication history of
    ///   `tenant`'s route, from its unrouted reservation by the transfer
    ///   `operation_id` at lifecycle generation `lifecycle_generation`,
    ///   resolved through the current authenticated provenance head.
    /// - A missing legacy or genesis record is `Unsupported`, never
    ///   backfilled from today's state.
    /// - Refuses until packet R implements it.
    pub(in crate::server) fn no_reader_route_history(
        &self,
        tenant: &str,
        operation_id: &str,
        lifecycle_generation: u64,
    ) -> no_readers::Result<no_readers::RouteHistory> {
        let _ = (tenant, operation_id, lifecycle_generation);
        Err(no_readers::Outcome::Unsupported {
            reason: "DD-009 E7 packet R: the authenticated route provenance is not implemented yet"
                .into(),
        })
    }
}

/// Item 0 pins the scaffold; packet R replaces this with its red-first
/// tests (`dd009-e7-scope.md`).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::Memory;

    #[test]
    fn item0_the_route_history_scaffold_is_unsupported() {
        let objects = Objects::new(Arc::new(Memory::default()), "control-state.json");
        assert!(matches!(
            objects.no_reader_route_history(&"0".repeat(32), &"1".repeat(32), 1),
            Err(no_readers::Outcome::Unsupported { .. })
        ));
    }
}
