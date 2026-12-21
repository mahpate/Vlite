//! DD-009 S2 witnesses of one attempt: its intent, `image.json`,
//! `receipt.json` and `quarantine.json`. Tests and offline readers decode
//! them strictly; no data route serves them. None holds a credential or a
//! key: the target is the authority's storage locator, which never carries
//! one.

use std::{io::Read, path::Path};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::server::cloud_backup::{Target, is_sha256, lower_hex, valid_set_id};

pub(in crate::server) const INTENT_SCHEMA: &str = "vlite.writer-image-intent/1";
pub(in crate::server) const IMAGE_SCHEMA: &str = "vlite.writer-image/1";
pub(in crate::server) const RECEIPT_SCHEMA: &str = "vlite.writer-image-receipt/1";
pub(in crate::server) const QUARANTINE_SCHEMA: &str = "vlite.writer-image-quarantine/1";
/// Largest witness file read.
pub(in crate::server::writer_authority) const MAX_WITNESS_BYTES: u64 = 64 * 1024;

/// How far an attempt got. `image.json` moves from `intent` to `restored` to
/// `claimed`, or to `quarantined` from any of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::server) enum Stage {
    Intent,
    Restored,
    Claimed,
    Quarantined,
}

/// The exact base an attempt restores: the authority's `base` tuple.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct BaseRef {
    pub set_id: String,
    pub epoch: u64,
    pub sequence: u64,
    pub manifest_sha256: String,
}

/// The identity every witness of one attempt repeats: the tenant scope and
/// lineage, the authority target, E, the nonce, the one authority
/// observation (its revision and ETag) and the base.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct AttemptRecord {
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub target: Target,
    pub epoch: u64,
    pub nonce: String,
    pub revision: String,
    pub etag: String,
    pub base: BaseRef,
}

/// The restored database: its commits (the base sequence), bytes and SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Restored {
    pub commits: u64,
    pub bytes: u64,
    pub database_sha256: String,
}

/// `intents/a-<nonce>.json`: the attempt is registered before it exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Intent {
    pub schema: String,
    pub attempt: AttemptRecord,
    pub created_unix_ms: u64,
}

/// `image.json`: restore progress and the opened-image witness.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Image {
    pub schema: String,
    pub attempt: AttemptRecord,
    pub stage: Stage,
    pub restored: Option<Restored>,
    pub created_unix_ms: u64,
}

/// `receipt.json`: the attempt's confirmed claim.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Receipt {
    pub schema: String,
    pub attempt: AttemptRecord,
    pub writer_id: String,
    pub claim_epoch: u64,
    pub claim_revision: String,
    pub claimed_unix_ms: u64,
}

/// `quarantine.json`: why the attempt stopped and the stage it reached.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Quarantine {
    pub schema: String,
    pub attempt: AttemptRecord,
    pub reason: String,
    pub stage: Stage,
    pub quarantined_unix_ms: u64,
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && lower_hex(value.as_bytes())
}

impl AttemptRecord {
    pub(in crate::server) fn validate(&self) -> Result<(), &'static str> {
        let id = |id: &str| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        if !id(&self.installation_id)
            || !id(&self.scope_id)
            || !hex(&self.lineage, 16)
            || self.target.validate().is_err()
            || !hex(&self.nonce, 32)
            || self.nonce.bytes().all(|b| b == b'0')
            || !hex(&self.revision, 32)
            || !(1..=256).contains(&self.etag.len())
            || self.etag.chars().any(char::is_control)
            || !valid_set_id(&self.base.set_id)
            || !is_sha256(&self.base.manifest_sha256)
            || self.base.epoch == 0
            || self.base.epoch >= self.epoch
        {
            return Err("the writer image attempt identity is invalid");
        }
        Ok(())
    }
}

/// A witness file: strict JSON that `check` accepts.
pub(in crate::server) trait Witness: Serialize + DeserializeOwned {
    fn check(&self) -> Result<(), &'static str>;
}

impl Witness for Intent {
    fn check(&self) -> Result<(), &'static str> {
        if self.schema != INTENT_SCHEMA {
            return Err("unsupported writer image intent schema");
        }
        self.attempt.validate()
    }
}

impl Witness for Image {
    fn check(&self) -> Result<(), &'static str> {
        if self.schema != IMAGE_SCHEMA {
            return Err("unsupported writer image schema");
        }
        self.attempt.validate()?;
        match (self.stage, &self.restored) {
            (Stage::Intent | Stage::Quarantined, None) => Ok(()),
            (Stage::Restored | Stage::Claimed | Stage::Quarantined, Some(restored))
                if restored.commits == self.attempt.base.sequence
                    && is_sha256(&restored.database_sha256) =>
            {
                Ok(())
            }
            _ => Err("the writer image stage and restore disagree"),
        }
    }
}

impl Witness for Receipt {
    fn check(&self) -> Result<(), &'static str> {
        if self.schema != RECEIPT_SCHEMA {
            return Err("unsupported writer image receipt schema");
        }
        self.attempt.validate()?;
        if !hex(&self.writer_id, 32)
            || self.claim_epoch != self.attempt.epoch
            || !hex(&self.claim_revision, 32)
        {
            return Err("the writer image receipt does not name a claim at E");
        }
        Ok(())
    }
}

impl Witness for Quarantine {
    fn check(&self) -> Result<(), &'static str> {
        if self.schema != QUARANTINE_SCHEMA {
            return Err("unsupported writer image quarantine schema");
        }
        self.attempt.validate()?;
        if !(1..=64).contains(&self.reason.len())
            || !self
                .reason
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || self.stage == Stage::Quarantined
        {
            return Err("the writer image quarantine reason or stage is invalid");
        }
        Ok(())
    }
}

/// Encodes a valid witness.
pub(in crate::server) fn encode<T: Witness>(witness: &T) -> Result<Vec<u8>, String> {
    witness
        .check()
        .map_err(|message| format!("internal_error: {message}"))?;
    serde_json::to_vec(witness).map_err(|error| format!("internal_error: {error}"))
}

/// Decodes a witness strictly: unknown fields and invalid values refuse.
pub(in crate::server) fn decode<T: Witness>(bytes: &[u8]) -> Result<T, String> {
    let witness: T = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid_input: invalid writer image witness: {error}"))?;
    witness
        .check()
        .map_err(|message| format!("invalid_input: {message}"))?;
    Ok(witness)
}

/// Reads and decodes one witness file, at most 64 KiB.
pub(in crate::server) fn read<T: Witness>(path: &Path) -> Result<T, String> {
    let unreadable =
        |error: std::io::Error| format!("invalid_input: cannot read {}: {error}", path.display());
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(unreadable)?
        .take(MAX_WITNESS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > MAX_WITNESS_BYTES {
        return Err(format!(
            "invalid_input: {} is larger than {MAX_WITNESS_BYTES} bytes",
            path.display()
        ));
    }
    decode(&bytes)
}
