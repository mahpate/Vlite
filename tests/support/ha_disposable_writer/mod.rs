//! DD-009 S7 harness support: S7a's infrastructure and S7b's control-client
//! wiring. One fixture per case owns a fresh Azurite container pair with a
//! durable ownership roster, a private temporary root outside the checkout,
//! control capability files, owned `vlite-server` children with separate
//! bounded output drains, an outer watchdog, and the evidence packaging of a
//! failure. A child spawned with a capability gets one `control::Control`
//! over S2d's private channel (D2), and its stderr drain captures the
//! control journal and any startup refusal into the evidence.
//!
//! Std plus the crate's existing dependencies only. Azurite on loopback
//! only; no Azure and no cloud credentials. Design: sections "S7a
//! implementation" and "S7b implementation" of
//! docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s7-harness.md.
// Scenario rows use parts of this layer that its self-tests do not.
#![allow(dead_code)]

#[path = "../ha_control/mod.rs"]
pub mod ha_control;

pub mod blob;
pub mod capability;
pub mod capture;
pub mod control;
pub mod endpoint;
pub mod evidence;
pub mod fixture;
pub mod frames;
pub mod http;
pub mod process;
pub mod watchdog;

mod error;

pub use error::{HarnessError, HarnessResult, Kind};

/// Lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `N` bytes from the operating system's generator, never all zero.
fn fresh_bytes<const N: usize>(kind: Kind) -> HarnessResult<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes)
        .map_err(|error| HarnessError::new(kind, format!("system randomness: {error}")))?;
    if bytes.iter().all(|&byte| byte == 0) {
        return Err(HarnessError::new(
            kind,
            "system randomness returned only zero bytes",
        ));
    }
    Ok(bytes)
}

/// A lowercase `[a-z0-9-]` slug of `text`, at most `max` bytes.
fn slug(text: &str, max: usize) -> String {
    let slug: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(max)
        .collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        "case".into()
    } else {
        slug.to_owned()
    }
}
