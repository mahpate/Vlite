//! DD-009 E7, lane I: the production composition of the transfer suffix.
//!
//! - [`ProductionPorts`] is E5's `SuffixPorts`, one adapter per port:
//!   - packet R's handoff and route;
//!   - packet S's startup;
//!   - S3's existing admission adapter (`writer_fence::admission_record`);
//!   - packet K's closure replay;
//!   - packet V's classification.
//!
//!   The adapters share one expected boundary, never one cached
//!   observation.
//! - [`run`] is the production run of one invocation.
//!   - It installs every resource fence before dispatch.
//!   - It runs E5's driver.
//!   - It returns E5's own `SuffixResult`: Pending keeps custody, and only
//!     E5's resolved completion reaches E6.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): [`run`] refuses
//! `qualification_missing`, and nothing constructs the ports outside
//! tests. `work` still injects `transfer::Unqualified` (ruling D9).
#![allow(dead_code)]

use super::{
    SuffixResult,
    closure_adapter::ClosureAdapter,
    driver::{IdentityContext, SuffixPorts},
    qualification::VerifiedSuffixQualification,
    route_adapter::{HandoffAdapter, RouteAdapter},
    startup_adapter::StartupAdapter,
};
use crate::server::{
    ApiError,
    image_quarantine::production::ClassificationAdapter,
    tenant_provisioning::{Operations, SuffixOwned, TransferLanded},
    writer_fence::admission_record::Adapter as AdmissionAdapter,
};

/// E5's ports in production for one suffix-owned transfer (lane I).
pub(super) struct ProductionPorts {
    handoff: HandoffAdapter,
    startup: StartupAdapter,
    admission: AdmissionAdapter,
    route: RouteAdapter,
    closure: ClosureAdapter,
    classification: ClassificationAdapter,
}

impl SuffixPorts for ProductionPorts {
    type Handoff = HandoffAdapter;
    type Startup = StartupAdapter;
    type Admission = AdmissionAdapter;
    type Route = RouteAdapter;
    type Closure = ClosureAdapter;
    type Classification = ClassificationAdapter;
    fn handoff(&self) -> &HandoffAdapter {
        &self.handoff
    }
    fn startup(&self) -> &StartupAdapter {
        &self.startup
    }
    fn admission(&self) -> &AdmissionAdapter {
        &self.admission
    }
    fn route(&self) -> &RouteAdapter {
        &self.route
    }
    fn closure(&self) -> &ClosureAdapter {
        &self.closure
    }
    fn classification(&self) -> &ClassificationAdapter {
        &self.classification
    }
}

/// Lane I's production run (frozen by item 0): the suffix `owned`,
/// claimed over `landed`, run by E5's driver over [`ProductionPorts`] with
/// the invocation's `context`, under G's `qualification`. Refuses until
/// lane I implements it (item 8).
pub(in crate::server) fn run(
    ops: &Operations,
    owned: &SuffixOwned,
    landed: &TransferLanded,
    context: &IdentityContext,
    qualification: &VerifiedSuffixQualification,
) -> Result<SuffixResult, ApiError> {
    let _ = (ops, owned, landed, context, qualification);
    Err(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        "DD-009 E7 lane I: the production suffix composition is not implemented yet, so the steps after T do not run",
    ))
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
