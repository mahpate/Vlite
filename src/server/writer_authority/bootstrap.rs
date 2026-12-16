//! DD-009 S7 bootstrap (coordinator ruling, 2026-12-02), test and
//! fault-barrier builds only: the one trusted prepare-transfer CAS, "a
//! dedicated trusted bootstrap adapter exposing only that same CAS" (S7
//! section 1). The S2d control's `prepare-transfer` and
//! `vlite-server authority prepare-transfer` both run
//! [`prepare_transfer_once`], so the two cannot drift. A release build has
//! neither.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::super::authority::{AuthorityError, AuthorityStore, Observed};
use super::{AUTHORITY_USAGE, WriterAuthority};

/// The record a caller expects before its one CAS: the epoch, revision and
/// ETag of one observation (S7 takes all three from one `authority show`).
pub(in crate::server::writer_authority) struct Expected<'a> {
    pub epoch: u64,
    pub revision: &'a str,
    pub etag: &'a str,
    /// The successor's template binding: required, and fresh, on a bound
    /// record ([`AuthorityStore::prepare_transfer_rebinding`]).
    pub binding: Option<&'a str>,
}

/// Each step of [`prepare_transfer_once`], as it happens; the S2d control
/// journals them.
pub(in crate::server::writer_authority) enum Step<'a> {
    Observed(&'a Observed),
    Cas(&'a Result<Observed, AuthorityError>),
    Readback(&'a Result<Observed, AuthorityError>),
}

/// Why [`prepare_transfer_once`] did not confirm its one CAS.
#[derive(Debug)]
pub(in crate::server::writer_authority) enum Refused {
    /// The record could not be read: nothing was sent.
    Read(AuthorityError),
    /// The record read is not the expected one: nothing was sent.
    Mismatch(Observed),
    /// The CAS failed, and the readback taken after it. `Unresolved` when
    /// its outcome is unknown: its answer lost, and its own record not read
    /// back. `Lost` only when the store refused it definitely.
    Cas(AuthorityError, Result<Observed, AuthorityError>),
    /// The CAS applied, and the readback that would confirm it failed.
    Readback(Observed, AuthorityError),
    /// The CAS applied, and a different record was read back.
    Changed(Observed, Observed),
}

/// One read, compared with `expected` and the caller's own `admits`, then one
/// [`AuthorityStore::prepare_transfer_proven`] and one readback, which must
/// equal the CAS's result. Nothing is retried: an uncertain CAS is reported,
/// never repeated.
// Each refusal keeps its observations whole, for the control's journal and
// the command's report (as `AuthorityError::HeadMoved` does).
#[allow(clippy::result_large_err)]
pub(in crate::server::writer_authority) fn prepare_transfer_once(
    store: &AuthorityStore,
    expected: &Expected<'_>,
    admits: impl FnOnce(&Observed) -> bool,
    mut step: impl FnMut(Step<'_>),
) -> Result<(Observed, Observed), Refused> {
    let observed = store.read().map_err(Refused::Read)?;
    step(Step::Observed(&observed));
    if observed.record.epoch != expected.epoch
        || observed.record.revision != expected.revision
        || observed.etag != expected.etag
        || !admits(&observed)
    {
        return Err(Refused::Mismatch(observed));
    }
    let cas = store.prepare_transfer_proven(
        &observed,
        expected.epoch,
        expected.revision,
        expected.binding,
    );
    step(Step::Cas(&cas));
    let readback = store.read();
    step(Step::Readback(&readback));
    match (cas, readback) {
        (Err(error), readback) => Err(Refused::Cas(error, readback)),
        (Ok(cas), Err(error)) => Err(Refused::Readback(cas, error)),
        (Ok(cas), Ok(readback)) if cas != readback => Err(Refused::Changed(cas, readback)),
        (Ok(cas), Ok(readback)) => Ok((cas, readback)),
    }
}

/// An observation as the control journals it and the command prints it.
pub(in crate::server::writer_authority) fn observation(value: &Observed) -> Value {
    json!({"record": value.record, "etag": value.etag})
}

/// `authority prepare-transfer`'s own flags: the three expectations, all
/// required, and the optional replacement binding.
pub(in crate::server::writer_authority) const FLAGS: [&str; 4] = [
    "--expected-epoch",
    "--expected-revision",
    "--expected-etag",
    "--authority-binding",
];

/// The longest `--expected-etag` accepted.
const MAX_ETAG: usize = 256;

/// `vlite-server authority prepare-transfer` (test and fault-barrier builds
/// only): [`prepare_transfer_once`] against the target's authority, from the
/// epoch, revision and ETag of one `authority show`. Every argument is
/// checked before the target is read. It prints
/// `{"cas": ..., "readback": ...}`. Its refusals carry the S2d control's
/// codes, except that an unknown outcome is `transfer_unresolved`, which the
/// binary exits 4 with: the CAS's answer lost and its own record not read
/// back, or its readback lost. Nothing is retried.
pub(in crate::server::writer_authority) fn command(
    mut values: BTreeMap<&'static str, OsString>,
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
) -> Result<Value, String> {
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {AUTHORITY_USAGE}");
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(&format!("{name} is required")))
    };
    let target = PathBuf::from(required("--target-file")?);
    let epoch = required("--expected-epoch")?
        .into_string()
        .ok()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse::<u64>().ok())
        .filter(|epoch| *epoch > 0)
        .ok_or_else(|| usage("--expected-epoch must be a positive decimal integer"))?;
    let revision = required("--expected-revision")?
        .into_string()
        .ok()
        .filter(|revision| super::super::tenant_provisioning::is_hex(revision, 32))
        .ok_or_else(|| usage("--expected-revision must be 32 lowercase hexadecimal characters"))?;
    let etag = required("--expected-etag")?
        .into_string()
        .ok()
        .filter(|etag| {
            !etag.is_empty() && etag.len() <= MAX_ETAG && !etag.chars().any(char::is_control)
        })
        .ok_or_else(|| usage("--expected-etag must be 1 to 256 characters without controls"))?;
    let binding = match values.remove("--authority-binding") {
        None => None,
        Some(value) => Some(super::binding_argument(value, usage)?),
    };
    let key = values.remove("--shared-key-file").map(PathBuf::from);
    let authority = connect(&target, key.as_deref())?;
    let expected = Expected {
        epoch,
        revision: &revision,
        etag: &etag,
        binding: binding.as_deref(),
    };
    prepare_transfer_once(&authority.store, &expected, |_| true, |_| {})
        .map(
            |(cas, readback)| json!({"cas": observation(&cas), "readback": observation(&readback)}),
        )
        .map_err(refusal)
}

/// The command's typed refusal, with what it observed.
fn refusal(refused: Refused) -> String {
    let read = |result: &Result<Observed, AuthorityError>| match result {
        Ok(observed) => observation(observed),
        Err(error) => json!({"error": format!("{error:?}")}),
    };
    match refused {
        Refused::Read(error) => format!("authority_read: {error:?}; nothing was sent"),
        Refused::Mismatch(observed) => format!(
            "authority_mismatch: intent does not match observation; nothing was sent; observed {}",
            observation(&observed)
        ),
        Refused::Cas(AuthorityError::Unresolved, readback) => format!(
            "transfer_unresolved: the CAS outcome is unknown and it is never retried; {}",
            json!({"cas": {"error": "Unresolved"}, "readback": read(&readback)})
        ),
        Refused::Cas(error, readback) => format!(
            "authority_cas: {error:?}; {}",
            json!({"readback": read(&readback)})
        ),
        Refused::Readback(cas, error) => format!(
            "transfer_unresolved: the CAS applied and its readback failed; it is never retried; {}",
            json!({"cas": observation(&cas), "readback": {"error": format!("{error:?}")}})
        ),
        Refused::Changed(cas, readback) => format!(
            "readback_changed: authority changed after CAS; {}",
            json!({"cas": observation(&cas), "readback": observation(&readback)})
        ),
    }
}
