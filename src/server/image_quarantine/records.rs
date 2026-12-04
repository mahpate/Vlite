//! Immutable payloads become visible only through the per-lineage CAS ledger.
use super::*;
use crate::server::cloud_backup::{Cond, ObjectStore, StoreError};
use crate::server::tenant_provisioning::trusted_invocation::SuffixCustody;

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
    commit: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner: Option<ResourceOwner>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourceOwner {
    operation: String,
    generation: u64,
    owner: String,
    fence: u64,
    reservation: String,
    reservation_generation: u64,
}

impl From<&Lifecycle> for ResourceOwner {
    fn from(lifecycle: &Lifecycle) -> Self {
        Self {
            operation: lifecycle.operation.clone(),
            generation: lifecycle.generation,
            owner: lifecycle.owner.clone(),
            fence: lifecycle.fence,
            reservation: lifecycle.reservation.clone(),
            reservation_generation: lifecycle.reservation_generation,
        }
    }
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

pub(in crate::server) struct ObjectRecordStore<'a, S: ?Sized, O: ?Sized> {
    store: &'a S,
    ownership: &'a O,
    namespace: String,
    head: String,
    context: Context,
    #[cfg(test)]
    legacy_fixture: bool,
}

impl<'a, S: ObjectStore + ?Sized, O: RecordOwnership + ?Sized> ObjectRecordStore<'a, S, O> {
    pub fn fenced(
        store: &'a S,
        authority_prefix: &str,
        context: Context,
        ownership: &'a O,
    ) -> Evidence<Self>
    where
        O: SuffixCustody,
    {
        Self::open(store, authority_prefix, context, ownership)
    }

    pub fn locator(&self) -> String {
        self.head.clone()
    }

    /// Retire every previously admitted append at the same conditional head.
    pub fn take_over(&self, lifecycle: &Lifecycle) -> Evidence<()> {
        if lifecycle.context != self.context || !valid_lifecycle(lifecycle) {
            return Err(Unknown::Invalid("classification resource owner"));
        }
        self.ownership.check(lifecycle)?;
        let (etag, head, chain) = self.state()?;
        let owner = ResourceOwner::from(lifecycle);
        if let Some(installed) = &head.owner {
            if installed == &owner {
                self.ownership.check(lifecycle)?;
                return Ok(());
            }
            if owner.fence <= installed.fence
                || owner.reservation_generation < installed.reservation_generation
            {
                return Err(Unknown::Changed);
            }
        }
        if let Some(prior) = chain.first() {
            check_owner_transition(&ResourceOwner::from(&prior.record.lifecycle), &owner)?;
        }
        let bytes = encode(&Head {
            commit: head.commit,
            owner: Some(owner.clone()),
        })?;
        self.ownership.check(lifecycle)?;
        let condition = match &etag {
            Some(etag) => Cond::Match(etag),
            None => Cond::Create,
        };
        match self.store.put(&self.head, &bytes, condition) {
            Ok(_) | Err(StoreError::Unknown(_)) => {
                let (_, installed, _) = self.state()?;
                if installed.owner.as_ref() != Some(&owner) {
                    return Err(Unknown::Changed);
                }
                self.ownership.check(lifecycle)
            }
            Err(StoreError::Conflict) => Err(Unknown::Changed),
            Err(_) => Err(Unknown::Persistence),
        }
    }

    pub fn read_exact(
        &self,
        digest: [u8; 32],
        lifecycle: &Lifecycle,
        dependencies: &Dependencies,
        boundary: &impl AuthorityView,
    ) -> Evidence<StoredClassification> {
        self.ownership.check(lifecycle)?;
        let (_, head, chain) = self.state()?;
        self.check_installed(&head, lifecycle)?;
        let record = Self::find_record(chain, digest)?;
        if record.classification.lifecycle != *lifecycle
            || record.classification.dependencies != *dependencies
        {
            return Err(Unknown::Changed);
        }
        if boundary.authority()? != record.classification.authority
            || boundary.dependencies()? != *dependencies
        {
            return Err(Unknown::Changed);
        }
        let (_, current, _) = self.state()?;
        self.check_installed(&current, lifecycle)?;
        self.ownership.check(lifecycle)?;
        Ok(record)
    }

    /// Only the pre-fence encoding fixtures can produce legacy chains.
    /// Production uses `fenced`; legacy history remains readable there.
    #[cfg(test)]
    pub fn new(
        store: &'a S,
        authority_prefix: &str,
        context: Context,
        ownership: &'a O,
    ) -> Evidence<Self> {
        let mut result = Self::open(store, authority_prefix, context, ownership)?;
        result.legacy_fixture = true;
        Ok(result)
    }

    fn open(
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
            #[cfg(test)]
            legacy_fixture: false,
        })
    }

    fn object(&self, kind: &str, digest: &[u8; 32]) -> String {
        format!("{}{kind}/{}", self.namespace, hex(digest))
    }

    pub fn no_resume(&self, key: &ProvisionalKey) -> Evidence<bool> {
        if key.context != self.context {
            return Err(Unknown::Invalid("no-resume context"));
        }
        let (_, _, chain) = self.state()?;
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

    fn immutable(&self, name: &str, bytes: &[u8], lifecycle: &Lifecycle) -> Evidence<()> {
        #[cfg(test)]
        if self.legacy_fixture {
            return self.put_immutable(name, bytes);
        }
        RecordOwnership::check(self.ownership, lifecycle)?;
        self.put_immutable(name, bytes)
    }

    fn put_immutable(&self, name: &str, bytes: &[u8]) -> Evidence<()> {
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

    fn check_installed(&self, head: &Head, lifecycle: &Lifecycle) -> Evidence<()> {
        #[cfg(test)]
        if self.legacy_fixture && head.owner.is_none() {
            return Ok(());
        }
        if head.owner.as_ref() != Some(&ResourceOwner::from(lifecycle)) {
            return Err(Unknown::Changed);
        }
        Ok(())
    }

    fn state(&self) -> Evidence<(Option<String>, Head, Vec<Committed>)> {
        let head = match self.store.get(&self.head, MAX_RECORD) {
            Ok(head) => head,
            Err(StoreError::NotFound) => {
                return Ok((
                    None,
                    Head {
                        commit: None,
                        owner: None,
                    },
                    Vec::new(),
                ));
            }
            Err(_) => return Err(Unknown::Persistence),
        };
        if head.etag.is_empty() {
            return Err(Unknown::Persistence);
        }
        let decoded: Head = decode(&head.bytes)?;
        if let Some(owner) = &decoded.owner
            && (owner.operation.is_empty()
                || owner.generation == 0
                || owner.owner.is_empty()
                || owner.fence == 0
                || owner.reservation.is_empty()
                || owner.reservation_generation == 0)
        {
            return Err(Unknown::Persistence);
        }
        if decoded.commit.is_none() && decoded.owner.is_none() {
            return Err(Unknown::Persistence);
        }
        let mut next = decoded.commit;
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
        if let (Some(owner), Some(committed)) = (&decoded.owner, chain.first()) {
            check_owner_transition(&ResourceOwner::from(&committed.record.lifecycle), owner)?;
        }
        Ok((Some(head.etag), decoded, chain))
    }

    fn find_record(chain: Vec<Committed>, digest: [u8; 32]) -> Evidence<StoredClassification> {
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

impl<S: ObjectStore + ?Sized, O: RecordOwnership + ?Sized> DurableRecordStore
    for ObjectRecordStore<'_, S, O>
{
    fn append(&self, record: &Classification, record_digest: [u8; 32]) -> Evidence<()> {
        self.ownership.check(&record.lifecycle)?;
        self.validate_record(record, record_digest)?;
        let bytes = encode(&Payload {
            encoding: record.schema,
            classification: record.clone(),
        })?;
        let (etag, head, chain) = self.state()?;
        self.check_installed(&head, &record.lifecycle)?;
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
        self.immutable(
            &self.object("payloads", &commit.payload_digest),
            &bytes,
            &record.lifecycle,
        )?;
        let commit_bytes = encode(&commit)?;
        let id = hash(&commit_bytes);
        self.immutable(
            &self.object("commits", &id),
            &commit_bytes,
            &record.lifecycle,
        )?;
        let head_bytes = encode(&Head {
            commit: Some(id),
            owner: head.owner.clone(),
        })?;
        self.ownership.check(&record.lifecycle)?;
        let condition = match &etag {
            Some(etag) => Cond::Match(etag),
            None => Cond::Create,
        };
        match self.store.put(&self.head, &head_bytes, condition) {
            Ok(_) => Ok(()),
            Err(StoreError::Unknown(_)) => {
                let (_, current, chain) = self.state()?;
                self.check_installed(&current, &record.lifecycle)?;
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
        let (_, _, chain) = self.state()?;
        Self::find_record(chain, digest)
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
    check_owner_transition(
        &ResourceOwner::from(&older.lifecycle),
        &ResourceOwner::from(&newer.lifecycle),
    )
}

fn check_owner_transition(a: &ResourceOwner, b: &ResourceOwner) -> Evidence<()> {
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
