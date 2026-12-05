//! DD-009 decision 41 (`dd009-d9-v1.md`): the D9 v1 readers behind G's
//! `LiveBindings`, for the `s8-campaign` domain only. Each reader is a
//! plain function over explicit inputs that refuses with G's
//! `qualification_missing`; lane I's `TrustedInvocation` delegates to them.
//!
//! Each packet declares its own modules on the line after its own marker,
//! so concurrent packets merge cleanly.

// P1: the producer policy, authorize and the controls.
pub(super) mod authorize;
pub(super) mod controls;
pub(super) mod policy;

// P2: runtime and capacity.
pub(super) mod capacity;
pub(super) mod runtime;

// P3: the S7 result.
pub(super) mod s7;

// P4: WP-B1, acceptance provenance and the prerequisites.
/// B-D9: the harness's candidate vectors through G's decode, digest and key.
#[cfg(test)]
mod candidate_tests;
pub(super) mod prerequisite;
pub(super) mod provenance;
pub(super) mod wp_b1;
