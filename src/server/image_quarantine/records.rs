//! Immutable payloads become visible only through the per-lineage CAS ledger.
use super::*;
use crate::server::cloud_backup::{Cond, ObjectStore, StoreError};

const MAX_RECORD: u64 = 1_048_576;
const MAX_REPLAY: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    encoding: u32,
    classification: Classification,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Commit {
    generation: u64,
    prior_commit: Option<[u8; 32]>,
    record_digest: [u8; 32],
    payload_digest: [u8; 32],
    operation: String,
    fence: u64,
    reservation_generation: u64,
    round: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Head {
    commit: [u8; 32],
}

struct Committed {
    id: [u8; 32],
    commit: Commit,
    record: Classification,
}

pub(in crate::server) trait RecordOwnership {
    /// Validate the current exact operation, owner, fence, reservation generation and round.
    fn check(&self, lifecycle: &Lifecycle) -> Evidence<()>;
}

pub(in crate::server) struct ObjectRecordStore<'a, S, O> {
    store: &'a S,
    ownership: &'a O,
    namespace: String,
    head: String,
    context: Context,
}

impl<'a, S: ObjectStore, O: RecordOwnership> ObjectRecordStore<'a, S, O> {
    pub fn new(
        store: &'a S,
        authority_prefix: &str,
        context: Context,
        ownership: &'a O,
    ) -> Evidence<Self> {
        if authority_prefix.is_empty() || !authority_prefix.ends_with('/') || !context.valid() {
            return Err(Unknown::Invalid("record namespace"));
        }
        let namespace = format!("{authority_prefix}image-quarantine/v1/");
        let lineage = encode(&(
            &context.incarnation,
            &context.scope,
            &context.lineage,
            &context.store_prefix,
        ))?;
        let head = format!("{namespace}lineages/{}/head", hex(&hash(&lineage)));
        Ok(Self {
            store,
            ownership,
            namespace,
            head,
            context,
        })
    }

    fn object(&self, kind: &str, digest: &[u8; 32]) -> String {
        format!("{}{kind}/{}", self.namespace, hex(digest))
    }

    pub fn no_resume(&self, key: &ProvisionalKey) -> Evidence<bool> {
        if key.context != self.context {
            return Err(Unknown::Invalid("no-resume context"));
        }
        let (_, chain) = self.chain()?;
        for committed in chain {
            for item in committed.record.items {
                if let Some(prior) = identity(&item)
                    && prior.context == key.context
                    && prior.epoch == key.epoch
                    && prior.nonce == key.nonce
                    && item.disposition == Disposition::Quarantined
                {
                    if prior.root != key.root {
                        return Err(Unknown::Persistence);
                    }
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn immutable(&self, name: &str, bytes: &[u8]) -> Evidence<()> {
        match self.store.put(name, bytes, Cond::Create) {
            Ok(_) => Ok(()),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                let existing = self
                    .store
                    .get(name, MAX_RECORD)
                    .map_err(|_| Unknown::Persistence)?;
                if existing.bytes != bytes {
                    return Err(Unknown::Persistence);
                }
                Ok(())
            }
            Err(_) => Err(Unknown::Persistence),
        }
    }

    fn chain(&self) -> Evidence<(Option<String>, Vec<Committed>)> {
        let head = match self.store.get(&self.head, MAX_RECORD) {
            Ok(head) => head,
            Err(StoreError::NotFound) => return Ok((None, Vec::new())),
            Err(_) => return Err(Unknown::Persistence),
        };
        if head.etag.is_empty() {
            return Err(Unknown::Persistence);
        }
        let mut next = Some(decode::<Head>(&head.bytes)?.commit);
        let mut chain: Vec<Committed> = Vec::new();
        while let Some(id) = next {
            if chain.len() == MAX_REPLAY {
                return Err(Unknown::Persistence);
            }
            let blob = self
                .store
                .get(&self.object("commits", &id), MAX_RECORD)
                .map_err(|_| Unknown::Persistence)?;
            if hash(&blob.bytes) != id {
                return Err(Unknown::Persistence);
            }
            let commit: Commit = decode(&blob.bytes)?;
            if commit.generation == 0
                || chain.last().is_some_and(|newer| {
                    commit.generation.checked_add(1) != Some(newer.commit.generation)
                })
            {
                return Err(Unknown::Persistence);
            }
            let payload = self
                .store
                .get(&self.object("payloads", &commit.payload_digest), MAX_RECORD)
                .map_err(|_| Unknown::Persistence)?;
            if hash(&payload.bytes) != commit.payload_digest {
                return Err(Unknown::Persistence);
            }
            let payload: Payload = decode(&payload.bytes)?;
            let record = payload.classification;
            self.validate_record(&record, commit.record_digest)?;
            if payload.encoding != record.schema
                || commit.operation != record.lifecycle.operation
                || commit.fence != record.lifecycle.fence
                || commit.reservation_generation != record.lifecycle.reservation_generation
                || commit.round != record.lifecycle.round
                || (commit.generation == 1) != commit.prior_commit.is_none()
            {
                return Err(Unknown::Persistence);
            }
            next = commit.prior_commit;
            chain.push(Committed { id, commit, record });
        }
        for index in (0..chain.len()).rev() {
            let newer = &chain[index].record;
            if let Some(older) = chain.get(index + 1) {
                check_transition(&older.record, newer)?;
            }
            for older in &chain[index + 1..] {
                check_no_resume(&older.record, newer)?;
            }
        }
        Ok((Some(head.etag), chain))
    }

    fn validate_record(&self, record: &Classification, expected: [u8; 32]) -> Evidence<()> {
        if digest(record) != expected
            || !matches!(record.schema, 1 | 2)
            || record.lifecycle.context != self.context
            || !valid_lifecycle(&record.lifecycle)
            || record.authority.context != self.context
            || record.authority.attempt != record.lifecycle.successor
            || record.authority.epoch != record.lifecycle.successor.epoch
            || record.authority.writer != record.lifecycle.successor.writer
            || record.authority.head != record.lifecycle.successor_head
            || record.mode != "quarantine_only"
            || record.destructive_effects != 0
            || record.capacity.writer_profile != self.context.writer_profile
            || record.capacity.measurement != self.context.measurement
            || (record.schema == 1
                && (self.context.measurement.is_some()
                    || record.items.iter().any(|i| i.provisional.is_some())))
            || (record.schema == 2 && self.context.measurement.is_none())
            || record.items.iter().any(|i| {
                !i.reasons.is_empty()
                    || i.charged_bytes.is_err()
                    || identity(i).is_none()
                    || identity(i)
                        .is_some_and(|key| key.context != self.context || key.root != i.root)
                    || i.key.as_ref().is_some_and(|key| {
                        key.context != self.context
                            || i.provisional
                                .as_ref()
                                .is_some_and(|p| p.epoch != key.epoch || p.nonce != key.nonce)
                    })
                    || i.disposition == Disposition::Unknown
            })
        {
            return Err(Unknown::Persistence);
        }
        Ok(())
    }
}

impl<S: ObjectStore, O: RecordOwnership> DurableRecordStore for ObjectRecordStore<'_, S, O> {
    fn append(&self, record: &Classification, record_digest: [u8; 32]) -> Evidence<()> {
        self.ownership.check(&record.lifecycle)?;
        self.validate_record(record, record_digest)?;
        let bytes = encode(&Payload {
            encoding: record.schema,
            classification: record.clone(),
        })?;
        let (etag, chain) = self.chain()?;
        for prior in &chain {
            check_no_resume(&prior.record, record)?;
        }
        if let Some(prior) = chain.first() {
            check_transition(&prior.record, record)?;
        }
        if chain
            .iter()
            .any(|c| c.commit.record_digest == record_digest && c.record == *record)
        {
            return Ok(());
        }
        if chain.len() == MAX_REPLAY {
            return Err(Unknown::Persistence);
        }
        let commit = Commit {
            generation: chain
                .first()
                .map_or(Some(1), |c| c.commit.generation.checked_add(1))
                .ok_or(Unknown::Persistence)?,
            prior_commit: chain.first().map(|c| c.id),
            record_digest,
            payload_digest: hash(&bytes),
            operation: record.lifecycle.operation.clone(),
            fence: record.lifecycle.fence,
            reservation_generation: record.lifecycle.reservation_generation,
            round: record.lifecycle.round.clone(),
        };
        self.immutable(&self.object("payloads", &commit.payload_digest), &bytes)?;
        let commit_bytes = encode(&commit)?;
        let id = hash(&commit_bytes);
        self.immutable(&self.object("commits", &id), &commit_bytes)?;
        let head = encode(&Head { commit: id })?;
        self.ownership.check(&record.lifecycle)?;
        let condition = match &etag {
            Some(etag) => Cond::Match(etag),
            None => Cond::Create,
        };
        match self.store.put(&self.head, &head, condition) {
            Ok(_) => Ok(()),
            Err(StoreError::Unknown(_)) => {
                let (_, chain) = self.chain()?;
                if chain.iter().any(|c| c.id == id && c.record == *record) {
                    Ok(())
                } else {
                    Err(Unknown::Persistence)
                }
            }
            Err(StoreError::Conflict) => Err(Unknown::Changed),
            Err(_) => Err(Unknown::Persistence),
        }
    }
    fn read_back(&self, digest: [u8; 32]) -> Evidence<StoredClassification> {
        let (_, chain) = self.chain()?;
        let committed = chain
            .into_iter()
            .find(|c| c.commit.record_digest == digest)
            .ok_or(Unknown::Persistence)?;
        Ok(StoredClassification {
            revision: committed.commit.generation,
            digest,
            classification: committed.record,
        })
    }
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn encode(value: &impl Serialize) -> Evidence<Vec<u8>> {
    let bytes = serde_json::to_vec(value).map_err(|_| Unknown::Persistence)?;
    if bytes.len() as u64 > MAX_RECORD {
        return Err(Unknown::Persistence);
    }
    Ok(bytes)
}

fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Evidence<T> {
    if bytes.len() as u64 > MAX_RECORD {
        return Err(Unknown::Persistence);
    }
    serde_json::from_slice(bytes).map_err(|_| Unknown::Persistence)
}

fn check_transition(older: &Classification, newer: &Classification) -> Evidence<()> {
    let a = &older.lifecycle;
    let b = &newer.lifecycle;
    if b.fence < a.fence
        || b.reservation_generation < a.reservation_generation
        || (b.fence == a.fence
            && (a.owner != b.owner
                || a.operation != b.operation
                || a.generation != b.generation
                || a.reservation != b.reservation
                || a.reservation_generation != b.reservation_generation))
    {
        return Err(Unknown::Changed);
    }
    Ok(())
}

fn identity(item: &Item) -> Option<ProvisionalKey> {
    item.provisional.clone().or_else(|| {
        item.key.as_ref().map(|k| ProvisionalKey {
            context: k.context.clone(),
            epoch: k.epoch,
            nonce: k.nonce.clone(),
            root: item.root.clone(),
        })
    })
}

fn check_no_resume(older: &Classification, newer: &Classification) -> Evidence<()> {
    for old in older
        .items
        .iter()
        .filter(|i| i.disposition == Disposition::Quarantined)
    {
        let old_key = identity(old).ok_or(Unknown::Persistence)?;
        for item in &newer.items {
            let key = identity(item).ok_or(Unknown::Persistence)?;
            if key.context == old_key.context
                && key.epoch == old_key.epoch
                && key.nonce == old_key.nonce
                && (key.root != old_key.root || item.disposition != Disposition::Quarantined)
            {
                return Err(Unknown::Persistence);
            }
        }
    }
    Ok(())
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
