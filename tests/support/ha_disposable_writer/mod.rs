//! DD-009 S7 harness support: S7a's infrastructure and S7b's control-client
//! wiring. One fixture per case owns a fresh Azurite container pair with a
//! durable ownership roster, a private temporary root outside the checkout,
//! control capability files, owned `vlite-server` children with separate
//! bounded output drains, an outer watchdog, and the evidence packaging of a
//! failure. A child spawned with a capability gets one `control::Control`
//! over S2d's private channel (D2), and its stderr drain captures the
//! control journal and any startup refusal into the evidence. `refusals`
//! names the typed startup refusals the rows assert. `bootstrap` takes a
//! fresh authority from a seed publication to R(E) through the binary's own
//! operator verbs, and `image_root` reads a writer image root without
//! writing: the server's offline attempt reader and a witness snapshot.
//! `capacity` generates a disposable start's writer-image capacity file from
//! the binary's own read-only probe, and checks it before writing it.
//! `successor` starts the successor B of a transfer on its own image root,
//! and checks that it reached S_B.
//!
//! Each target that loads this layer (`#[path]`, as
//! `tests/ha_disposable_writer_azurite.rs` does) declares its tests with
//! [`s7_test!`] and checks them against its own static list with
//! [`registered_tests`].
//!
//! Std plus the crate's existing dependencies only. Azurite on loopback
//! only; no Azure and no cloud credentials. Design: sections "S7a
//! implementation" and "S7b implementation" of
//! docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s7-harness.md.
// Scenario rows use parts of this layer that its self-tests do not.
#![allow(dead_code)]

/// Declares one harness test. Every one is ignored: it needs Linux and a
/// loopback Azurite, and runs with `--ignored --test-threads=1`.
macro_rules! s7_test {
    ($(#[$meta:meta])* fn $name:ident() $body:block) => {
        $(#[$meta])*
        #[test]
        #[ignore = "DD-009 S7 harness: Linux, loopback Azurite 3.38.0 in VLITE_AZURITE_BLOB_ENDPOINT; run with --ignored --test-threads=1"]
        fn $name() $body
    };
}
pub(crate) use s7_test;

#[path = "../ha_control/mod.rs"]
pub mod ha_control;

pub mod blob;
pub mod bootstrap;
pub mod capability;
pub mod capacity;
pub mod capture;
pub mod control;
pub mod endpoint;
pub mod evidence;
pub mod fixture;
pub mod frames;
pub mod http;
pub mod image_root;
pub mod process;
pub mod refusals;
pub mod seeding;
pub mod successor;
pub mod watchdog;

mod error;

pub use error::{HarnessError, HarnessResult, Kind};

/// The tests registered in the running test binary, sorted; with `ignored`,
/// only the ignored ones. A target compares them with its own static list,
/// so a cfg'd-out, renamed or unignored test fails the run.
pub fn registered_tests(ignored: bool) -> Vec<String> {
    let binary = std::env::current_exe().expect("the running test binary");
    let mut command = std::process::Command::new(binary);
    command.args(["--list", "--format", "terse"]);
    if ignored {
        command.arg("--ignored");
    }
    let output = command.output().expect("list the registered tests");
    assert!(output.status.success(), "{output:?}");
    let mut names: Vec<String> = String::from_utf8(output.stdout)
        .expect("test names are UTF-8")
        .lines()
        .filter_map(|line| line.strip_suffix(": test").map(str::to_owned))
        .collect();
    names.sort();
    names
}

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
