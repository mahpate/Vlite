//! DD-009 CR-S4-1b (I-5 to I-7): the first-head receipt of a disposable
//! writer's claim.
//!
//! Before its data latch opens, a disposable writer publishes the first head
//! the latch accepts as `{prefix}writer-attempts/v1/e-{E:020}/first-head.json`
//! in its coordination store, create-only and confirmed by an exact-bytes
//! readback. The receipt links S2's claim receipt (`claim.json`, CR-S4-1a
//! I-1) and the writer's memory-binding generation to that head, so `/ready`
//! implies a strict reader can enroll (CR-S4-1). It carries no timestamp:
//! the attempt fixes its bytes once, and every retry writes the same bytes.
#![cfg_attr(not(test), allow(dead_code))]

use serde::{Deserialize, Serialize};

use super::super::{
    authority::HeadRef,
    cloud_backup::{
        Cond, ObjectStore, StoreError, WRITER_ATTEMPTS, is_sha256, lower_hex, valid_set_id,
    },
};

pub(crate) const SCHEMA: &str = "vlite.writer-first-head/1";

/// The largest receipt the decoder accepts and a reader fetches.
pub(crate) const MAX_FIRST_HEAD_BYTES: u64 = 64 * 1024;

/// The largest integer a JSON reader keeps exactly: 2^53 - 1.
pub(crate) const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// The receipt. It encodes as compact JSON in this field order, so one
/// receipt has exactly one encoding.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FirstHead {
    pub schema: String,
    /// E: the epoch of the claim.
    pub epoch: u64,
    /// The claim's writer ID: 32 lowercase hexadecimal characters.
    pub writer_id: String,
    /// S2's startup nonce: 32 lowercase hexadecimal characters.
    pub attempt_nonce: String,
    /// SHA-256 of the exact `claim.json` bytes.
    pub claim_receipt_sha256: String,
    /// The first head: a baseline snapshot (no index) of epoch E.
    pub head: HeadRef,
    /// The authority revision and ETag that the head's CAS returned.
    pub head_revision: String,
    pub head_etag: String,
    /// The writer's memory-binding generation; 0 for none.
    pub memory_binding_generation: u64,
}

/// The coordination name of epoch `epoch`'s first-head receipt under the
/// authority record's `prefix`. S2's `claim.json` is its sibling. The
/// namespace is the one collection probes for managed writer history.
pub(crate) fn first_head_name(prefix: &str, epoch: u64) -> String {
    format!("{prefix}{WRITER_ATTEMPTS}v1/e-{epoch:020}/first-head.json")
}

impl FirstHead {
    fn valid(&self) -> bool {
        let hex = |value: &str| value.len() == 32 && lower_hex(value.as_bytes());
        // An opaque store token: printable ASCII without spaces.
        let token = |value: &str| {
            (1..=256).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
        };
        let head = &self.head;
        self.schema == SCHEMA
            && self.epoch >= 1
            && hex(&self.writer_id)
            && hex(&self.attempt_nonce)
            && self.attempt_nonce.bytes().any(|b| b != b'0')
            && is_sha256(&self.claim_receipt_sha256)
            && head.epoch == self.epoch
            && valid_set_id(&head.set_id)
            && is_sha256(&head.manifest_sha256)
            && head.index_sha256.is_none()
            && is_sha256(&head.chain_sha256)
            && hex(&self.head_revision)
            && token(&self.head_etag)
            && self.memory_binding_generation <= MAX_SAFE_INTEGER
    }

    /// The receipt's exact bytes. Refuses an invalid receipt.
    pub(crate) fn encode(&self) -> Result<Vec<u8>, &'static str> {
        if !self.valid() {
            return Err("first_head_invalid");
        }
        let bytes = serde_json::to_vec(self).map_err(|_| "first_head_invalid")?;
        if bytes.len() as u64 > MAX_FIRST_HEAD_BYTES {
            return Err("first_head_invalid");
        }
        Ok(bytes)
    }
}

/// The strict decoder (I-7): at most [`MAX_FIRST_HEAD_BYTES`], exactly the
/// receipt's fields with valid values, in its one canonical encoding.
pub(crate) fn decode_first_head(bytes: &[u8]) -> Result<FirstHead, &'static str> {
    if bytes.len() as u64 > MAX_FIRST_HEAD_BYTES {
        return Err("first_head_invalid");
    }
    let first: FirstHead = serde_json::from_slice(bytes).map_err(|_| "first_head_invalid")?;
    if first.encode()? != bytes {
        return Err("first_head_invalid");
    }
    Ok(first)
}

/// Why a publication established no receipt. The latch stays closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unpublished {
    /// Definitely not written: a retry writes the same bytes.
    Failed,
    /// The outcome is unknown and the readback did not settle it: a retry
    /// writes the same bytes, and its readback settles it.
    Unresolved,
    /// Other bytes hold the name: this attempt's receipt can never be
    /// published, so its latch never opens.
    Conflict,
}

impl Unpublished {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::Failed => "first_head_unpublished",
            Self::Unresolved => "first_head_unresolved",
            Self::Conflict => "first_head_conflict",
        }
    }
}

/// Publishes `bytes` at `name` create-only, confirmed by an exact-bytes
/// readback (I-6). The same bytes already at the name confirm it too: they
/// are an earlier write by this attempt whose response was lost.
pub(crate) fn publish(
    store: &dyn ObjectStore,
    name: &str,
    bytes: &[u8],
) -> Result<(), Unpublished> {
    match store.put(name, bytes, Cond::Create) {
        Ok(_) | Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
        Err(_) => return Err(Unpublished::Failed),
    }
    match store.get(name, MAX_FIRST_HEAD_BYTES) {
        Ok(blob) if blob.bytes == bytes => Ok(()),
        Ok(_) | Err(StoreError::TooLarge) => Err(Unpublished::Conflict),
        Err(_) => Err(Unpublished::Unresolved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};

    fn sample() -> FirstHead {
        FirstHead {
            schema: SCHEMA.into(),
            epoch: 7,
            writer_id: "0123456789abcdef0123456789abcdef".into(),
            attempt_nonce: "09".repeat(16),
            claim_receipt_sha256: "5c".repeat(32),
            head: HeadRef {
                epoch: 7,
                set_id: "20261202T000000Z-0123456789abcdef".into(),
                manifest_sha256: "a".repeat(64),
                index_sha256: None,
                sequence: 12,
                chain_sha256: "c".repeat(64),
            },
            head_revision: "fedcba9876543210fedcba9876543210".into(),
            head_etag: "\"17\"".into(),
            memory_binding_generation: 41,
        }
    }

    /// I-7: the receipt sits in the attempt namespace it shares with S2's
    /// `claim.json`, keyed by E in 20 digits.
    #[test]
    fn first_head_name_is_the_attempt_namespace_of_its_epoch() {
        assert_eq!(
            first_head_name("vlite/prod/", 7),
            "vlite/prod/writer-attempts/v1/e-00000000000000000007/first-head.json"
        );
        assert_eq!(
            first_head_name("", u64::MAX),
            "writer-attempts/v1/e-18446744073709551615/first-head.json"
        );
    }

    /// I-5: one exact encoding, with the nine fields in order and no
    /// timestamp, so a retry writes identical bytes.
    #[test]
    fn first_head_receipt_has_one_exact_encoding_without_a_timestamp() {
        let expected = format!(
            concat!(
                r#"{{"schema":"vlite.writer-first-head/1","epoch":7,"#,
                r#""writer_id":"0123456789abcdef0123456789abcdef","attempt_nonce":"{nonce}","#,
                r#""claim_receipt_sha256":"{claim}","#,
                r#""head":{{"epoch":7,"set_id":"20261202T000000Z-0123456789abcdef","#,
                r#""manifest_sha256":"{manifest}","index_sha256":null,"sequence":12,"#,
                r#""chain_sha256":"{chain}"}},"#,
                r#""head_revision":"fedcba9876543210fedcba9876543210","head_etag":"\"17\"","#,
                r#""memory_binding_generation":41}}"#,
            ),
            nonce = "09".repeat(16),
            claim = "5c".repeat(32),
            manifest = "a".repeat(64),
            chain = "c".repeat(64),
        );
        let bytes = sample().encode().unwrap();
        assert_eq!(String::from_utf8(bytes.clone()).unwrap(), expected);
        assert_eq!(sample().encode().unwrap(), bytes);
    }

    /// I-7: the strict decoder takes exactly the one encoding of a valid
    /// receipt.
    #[test]
    fn first_head_decoder_is_strict() {
        let bytes = sample().encode().unwrap();
        assert_eq!(decode_first_head(&bytes), Ok(sample()));
        let text = String::from_utf8(bytes).unwrap();
        let mut texts: Vec<(&str, String)> = vec![
            ("pretty", serde_json::to_string_pretty(&sample()).unwrap()),
            ("trailing space", format!("{text} ")),
            (
                "unknown field",
                text.replacen(r#""epoch":7,"#, r#""epoch":7,"published_unix_ms":1,"#, 1),
            ),
            (
                "missing field",
                text.replacen(r#","memory_binding_generation":41"#, "", 1),
            ),
            (
                "absent index",
                text.replacen(r#""index_sha256":null,"#, "", 1),
            ),
            (
                "reordered",
                text.replacen(
                    r#""schema":"vlite.writer-first-head/1","epoch":7,"#,
                    r#""epoch":7,"schema":"vlite.writer-first-head/1","#,
                    1,
                ),
            ),
            (
                "oversized",
                format!("{text}{}", " ".repeat(MAX_FIRST_HEAD_BYTES as usize)),
            ),
        ];
        type Change = fn(&mut FirstHead);
        let values: [(&str, Change); 14] = [
            ("schema", |f| f.schema = "vlite.writer-first-head/2".into()),
            ("epoch 0", |f| {
                f.epoch = 0;
                f.head.epoch = 0;
            }),
            ("head of another epoch", |f| f.head.epoch = 6),
            ("64-hex nonce", |f| f.attempt_nonce = "09".repeat(32)),
            ("zero nonce", |f| f.attempt_nonce = "0".repeat(32)),
            ("uppercase writer", |f| {
                f.writer_id = f.writer_id.to_uppercase()
            }),
            ("short claim digest", |f| {
                f.claim_receipt_sha256.truncate(62)
            }),
            ("checkpoint head", |f| {
                f.head.index_sha256 = Some("b".repeat(64))
            }),
            ("bad set id", |f| f.head.set_id = "set-1".into()),
            ("bad manifest", |f| f.head.manifest_sha256 = "A".repeat(64)),
            ("bad revision", |f| f.head_revision = "fedcba".into()),
            ("etag with a space", |f| f.head_etag = "\"1 7\"".into()),
            ("empty etag", |f| f.head_etag.clear()),
            ("generation 2^53", |f| {
                f.memory_binding_generation = MAX_SAFE_INTEGER + 1
            }),
        ];
        for (why, change) in values {
            let mut first = sample();
            change(&mut first);
            assert_eq!(first.encode(), Err("first_head_invalid"), "{why}");
            texts.push((why, serde_json::to_string(&first).unwrap()));
        }
        for (why, text) in texts {
            assert_eq!(
                decode_first_head(text.as_bytes()),
                Err("first_head_invalid"),
                "{why}"
            );
        }
    }

    /// I-6: create-only, confirmed by an exact-bytes readback. Only these
    /// exact bytes at the name confirm it; anything else there is a
    /// conflict and is left alone, and an outcome nothing settles stays
    /// unresolved.
    #[test]
    fn first_head_publication_is_create_only_and_confirmed_by_readback() {
        let name = first_head_name("test/", 7);
        let bytes = sample().encode().unwrap();
        let mut other = sample();
        other.attempt_nonce = "08".repeat(16);
        let other = other.encode().unwrap();

        let memory = Memory::default();
        assert_eq!(publish(&memory, &name, &bytes), Ok(()));
        assert_eq!(memory.raw(&name), Some(bytes.clone()));
        // The same bytes again, as after a lost response: confirmed as is.
        assert_eq!(publish(&memory, &name, &bytes), Ok(()));
        // Another attempt's receipt is never confirmed, nor overwritten.
        assert_eq!(publish(&memory, &name, &other), Err(Unpublished::Conflict));
        assert_eq!(memory.raw(&name), Some(bytes.clone()));

        // Landed, then answered unknown: confirmed by the readback.
        let memory = Memory::default();
        memory.fault(Op::Put, "first-head.json", Fault::After, 0, 1);
        assert_eq!(publish(&memory, &name, &bytes), Ok(()));
        assert_eq!(memory.raw(&name), Some(bytes.clone()));

        // Not landed, answered unknown: unresolved, and the retry of the
        // same bytes settles it.
        let memory = Memory::default();
        memory.fault(Op::Put, "first-head.json", Fault::Before, 0, 1);
        assert_eq!(
            publish(&memory, &name, &bytes),
            Err(Unpublished::Unresolved)
        );
        assert_eq!(memory.raw(&name), None);
        assert_eq!(publish(&memory, &name, &bytes), Ok(()));

        // A definite refusal writes nothing.
        let memory = Memory::default();
        memory.fault(Op::Put, "first-head.json", Fault::Refuse, 0, 1);
        assert_eq!(publish(&memory, &name, &bytes), Err(Unpublished::Failed));
        assert_eq!(memory.raw(&name), None);

        // A readback that cannot be read never counts as confirmed.
        let memory = Memory::default();
        memory.fault(Op::Get, "first-head.json", Fault::Refuse, 0, 1);
        assert_eq!(
            publish(&memory, &name, &bytes),
            Err(Unpublished::Unresolved)
        );
        assert_eq!(publish(&memory, &name, &bytes), Ok(()));

        // Oversized bytes at the name are not this receipt.
        let memory = Memory::default();
        memory.set_raw(&name, &vec![b' '; MAX_FIRST_HEAD_BYTES as usize + 1]);
        assert_eq!(publish(&memory, &name, &bytes), Err(Unpublished::Conflict));
    }
}
