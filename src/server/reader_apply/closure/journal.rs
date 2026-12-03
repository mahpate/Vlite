use super::*;

const INDEX_SCHEMA: &str = "vlite.reader-closure-index/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Owner {
    pub owner_digest: String,
    pub fence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) enum Event {
    Checkpoint { digest: String },
    ReleaseIntent { hold: String, drained: String },
    ReleaseSettled { hold: String, drained: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Entry {
    pub schema: String,
    pub binding: Binding,
    pub owner: Owner,
    pub previous: Option<String>,
    pub event: Event,
}

/// Reads are coherent and complete. Append atomically compares the current owner
/// and exact previous entry digest; takeover must retire previously admitted CASes.
pub(in crate::server) trait ClosureIndex {
    fn owner(&self, binding: &Binding) -> Result<Owner>;
    fn entries(&self, binding: &Binding) -> Result<Vec<Entry>>;
    fn append(&self, entry: &Entry) -> Result<()>;
}

pub(super) struct History {
    pub entries: Vec<Entry>,
    pub receipt: Option<ReaderReferenceClosureReceipt>,
    pub digest: Option<String>,
    pub prepared: Option<String>,
    /// The Prepared-to-Prepared step that installed the latest Prepared
    /// checkpoint, if one did.
    pub superseded: Option<Supersession>,
    pub intents: std::collections::BTreeSet<String>,
    pub settled: std::collections::BTreeSet<String>,
}

pub(super) fn check_owner(
    index: &impl ClosureIndex,
    binding: &Binding,
    owner: &Owner,
) -> Result<()> {
    if !sha(&owner.owner_digest) || owner.fence == 0 || index.owner(binding)? != *owner {
        return Err(ClosureError::Changed("closure owner or fence"));
    }
    Ok(())
}

pub(super) fn append(
    index: &impl ClosureIndex,
    binding: &Binding,
    owner: &Owner,
    entries: &[Entry],
    event: Event,
) -> Result<Vec<Entry>> {
    let entry = Entry {
        schema: INDEX_SCHEMA.into(),
        binding: binding.clone(),
        owner: owner.clone(),
        previous: entries
            .last()
            .map(encode)
            .transpose()?
            .map(|b| cloud::sha_hex(&b)),
        event,
    };
    check_owner(index, binding, owner)?;
    let mut expected = entries.to_vec();
    expected.push(entry);
    encode(&expected)?;
    let outcome = index.append(
        expected
            .last()
            .ok_or(ClosureError::Invalid("empty append"))?,
    );
    if index.entries(binding)? != expected {
        return Err(outcome
            .err()
            .unwrap_or(ClosureError::Changed("index readback")));
    }
    check_owner(index, binding, owner)?;
    Ok(expected)
}

pub(super) fn checkpoint(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    owner: &Owner,
    entries: &[Entry],
    receipt: &ReaderReferenceClosureReceipt,
) -> Result<String> {
    receipt.validate()?;
    check_owner(index, &receipt.plan.binding, owner)?;
    let digest = persist(port, &encode(receipt)?)?;
    append(
        index,
        &receipt.plan.binding,
        owner,
        entries,
        Event::Checkpoint {
            digest: digest.clone(),
        },
    )?;
    Ok(digest)
}

pub(super) fn load(
    port: &impl ClosurePort,
    index: &impl ClosureIndex,
    binding: &Binding,
    owner: &Owner,
) -> Result<History> {
    check_owner(index, binding, owner)?;
    let entries = index.entries(binding)?;
    // Both total encoded bytes and individual immutable payloads are bounded.
    encode(&entries)?;
    let mut history = History {
        entries: vec![],
        receipt: None,
        digest: None,
        prepared: None,
        superseded: None,
        intents: Default::default(),
        settled: Default::default(),
    };
    let mut previous = None;
    let mut fence = 0;
    for entry in &entries {
        if entry.schema != INDEX_SCHEMA
            || &entry.binding != binding
            || entry.previous != previous
            || !sha(&entry.owner.owner_digest)
            || entry.owner.fence == 0
            || entry.owner.fence < fence
            || entry.owner.fence > owner.fence
            || (entry.owner.fence == owner.fence && entry.owner != *owner)
        {
            return Err(ClosureError::Invalid("closure index chain"));
        }
        fence = entry.owner.fence;
        match &entry.event {
            Event::Checkpoint { digest } => {
                if !sha(digest) {
                    return Err(ClosureError::Invalid("checkpoint digest"));
                }
                let bytes = port.read_journal(digest)?;
                if cloud::sha_hex(&bytes) != *digest {
                    return Err(ClosureError::Invalid("checkpoint bytes"));
                }
                let raw: ReaderReferenceClosureReceipt = decode(&bytes)?;
                let receipt = if raw.phase == Phase::Closed {
                    ReaderReferenceClosureReceipt::decode(&bytes)?
                } else {
                    ReaderReferenceClosureReceipt::decode_checkpoint(&bytes)?
                };
                if &receipt.plan.binding != binding {
                    return Err(ClosureError::Changed("checkpoint binding"));
                }
                match &history.receipt {
                    None if receipt.phase == Phase::Prepared => {
                        history.prepared = Some(digest.clone());
                    }
                    Some(prior)
                        if prior.phase == Phase::Prepared && receipt.phase == Phase::Prepared =>
                    {
                        let mut expected = prior.clone();
                        expected.plan.route = receipt.plan.route.clone();
                        let superseding = expected == receipt
                            && receipt.plan.route.generation > prior.plan.route.generation;
                        if !superseding {
                            return Err(ClosureError::Changed("superseding plan"));
                        }
                        history.superseded = Some(Supersession {
                            predecessor: history
                                .digest
                                .clone()
                                .ok_or(ClosureError::Invalid("checkpoint absent"))?,
                            owner: entry.owner.clone(),
                        });
                        history.prepared = Some(digest.clone());
                    }
                    Some(prior)
                        if prior.phase == Phase::Prepared && receipt.phase == Phase::Drained =>
                    {
                        let mut expected = prior.clone();
                        expected.phase = Phase::Drained;
                        expected.serving = receipt.serving.clone();
                        expected.drain = receipt.drain.clone();
                        if expected != receipt {
                            return Err(ClosureError::Changed("drained plan"));
                        }
                    }
                    Some(prior)
                        if prior.phase == Phase::Drained && receipt.phase == Phase::Closed =>
                    {
                        let mut expected = prior.clone();
                        expected.phase = Phase::Closed;
                        if expected != receipt || history.settled.len() != prior.old_holds.len() {
                            return Err(ClosureError::Changed("closed release history"));
                        }
                    }
                    _ => return Err(ClosureError::Invalid("checkpoint transition")),
                }
                history.receipt = Some(receipt);
                history.digest = Some(digest.clone());
            }
            Event::ReleaseIntent { hold, drained } | Event::ReleaseSettled { hold, drained } => {
                let receipt = history
                    .receipt
                    .as_ref()
                    .ok_or(ClosureError::Invalid("release without checkpoint"))?;
                let next = receipt.old_holds.get(history.settled.len());
                if receipt.phase != Phase::Drained
                    || history.digest.as_ref() != Some(drained)
                    || next.is_none_or(|h| h.id != *hold)
                {
                    return Err(ClosureError::Invalid("release plan or order"));
                }
                match &entry.event {
                    Event::ReleaseIntent { .. } if history.intents.insert(hold.clone()) => {}
                    Event::ReleaseSettled { .. }
                        if history.intents.contains(hold)
                            && history.settled.insert(hold.clone()) => {}
                    _ => return Err(ClosureError::Invalid("release history")),
                }
            }
        }
        previous = Some(cloud::sha_hex(&encode(entry)?));
    }
    check_owner(index, binding, owner)?;
    history.entries = entries;
    Ok(history)
}
