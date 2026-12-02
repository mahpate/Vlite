use super::{Evidence, Unknown};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server) struct Context {
    pub profile: String,
    pub incarnation: String,
    pub scope: String,
    pub lineage: String,
    pub store_prefix: String,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server) struct Nonce([u8; 16]);

impl Nonce {
    pub fn from_bytes(bytes: &[u8]) -> Evidence<Self> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| Unknown::Invalid("nonce must be exactly 16 bytes"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server) struct AttemptKey {
    pub context: Context,
    pub epoch: u64,
    pub writer: String,
    pub nonce: Nonce,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::server) struct RootLocator {
    pub replica: String,
    pub process_start: String,
    pub private_volume: String,
    pub generated_child: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Claim {
    Applied,
    Lost,
    Relinquished,
    PreparationFailed,
    Pending,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Stage {
    Registered,
    Created,
    ManifestSynced,
    Prepared,
    Claimed,
    Disposed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct PreparedBinding {
    pub key: AttemptKey,
    pub root: RootLocator,
    pub observed_revision: u64,
    pub observed_etag: String,
    pub base_set: String,
    pub base_digest: String,
    pub base_epoch: u64,
    pub base_sequence: u64,
    pub receipt_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Attempt {
    pub schema: u32,
    pub key: AttemptKey,
    pub root: RootLocator,
    pub operation: String,
    pub intent_digest: String,
    pub prepared_digest: Evidence<String>,
    pub prepared: Evidence<PreparedBinding>,
    pub base_binding: Evidence<String>,
    pub stage: Stage,
    pub claim: Claim,
    pub no_resume: bool,
    pub effects_settled: Evidence<bool>,
    pub set_ids: Vec<String>,
    pub objects_digest: Evidence<String>,
    pub tombstone_revision: Evidence<u64>,
    pub late_upload: bool,
    pub age_seconds: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum Provenance {
    ExactPrivateChild,
    Alias,
    Reparse,
    UntrustedParent,
    LegacySuperseded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct RootObservation {
    pub root: RootLocator,
    pub provenance: Provenance,
    /// Allocated bytes including sidecars, sparse/deleted-open allocations and staging.
    pub allocated_bytes: Evidence<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Roster {
    pub schema: u32,
    pub operation: String,
    pub sealed: bool,
    pub revision: u64,
    pub attempts: Vec<Attempt>,
    pub observations: Vec<RootObservation>,
    pub complete: bool,
}

pub(in crate::server) trait AttemptInventory {
    /// Closed operation intents, retained older operations and exact metadata reconciliation.
    /// Registration must precede allocation; implementations must prohibit late unregistered work.
    fn roster(&self) -> Evidence<Roster>;
}

pub(super) fn validate(roster: &Roster, context: &Context, operation: &str) -> Evidence<()> {
    if roster.schema != 1 || roster.operation != operation || !roster.sealed || !roster.complete {
        return Err(Unknown::Invalid("closed roster coverage"));
    }
    let mut keys = std::collections::BTreeSet::new();
    let mut nonces = std::collections::BTreeSet::new();
    let mut roots = std::collections::BTreeSet::new();
    for attempt in &roster.attempts {
        if attempt.schema != 1
            || &attempt.key.context != context
            || !context.valid()
            || attempt.key.writer.is_empty()
            || attempt.operation.is_empty()
            || attempt.intent_digest.is_empty()
            || !attempt.root.valid()
        {
            return Err(Unknown::Invalid("attempt identity or intent"));
        }
        if !keys.insert(&attempt.key)
            || !nonces.insert(&attempt.key.nonce)
            || !roots.insert((&attempt.root.private_volume, &attempt.root.generated_child))
        {
            return Err(Unknown::Invalid("duplicate attempt nonce or root"));
        }
        nonempty(&attempt.base_binding)?;
        nonempty(&attempt.prepared_digest)?;
        let binding = attempt.prepared.as_ref().map_err(Clone::clone)?;
        if binding.key != attempt.key
            || binding.root != attempt.root
            || binding.observed_revision == 0
            || binding.observed_etag.is_empty()
            || binding.base_set.is_empty()
            || binding.base_epoch > attempt.key.epoch
            || attempt.base_binding.as_ref() != Ok(&binding.base_digest)
            || attempt.prepared_digest.as_ref() != Ok(&binding.receipt_digest)
        {
            return Err(Unknown::Invalid("prepared identity or base binding"));
        }
    }
    for attempt in &roster.attempts {
        if roster
            .observations
            .iter()
            .filter(|o| o.root == attempt.root)
            .count()
            != 1
        {
            return Err(Unknown::Missing("exact root observation"));
        }
    }
    for observation in &roster.observations {
        if !roster.attempts.iter().any(|a| a.root == observation.root) {
            return Err(Unknown::Invalid("unregistered root"));
        }
    }
    Ok(())
}

impl Context {
    pub fn valid(&self) -> bool {
        [
            &self.profile,
            &self.incarnation,
            &self.scope,
            &self.lineage,
            &self.store_prefix,
        ]
        .iter()
        .all(|s| !s.is_empty())
    }
}

impl RootLocator {
    pub fn valid(&self) -> bool {
        !self.replica.is_empty()
            && !self.process_start.is_empty()
            && !self.private_volume.is_empty()
            && !self.generated_child.is_empty()
            && self.generated_child != "."
            && self.generated_child != ".."
            && self
                .generated_child
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    }
}

pub(super) fn nonempty(value: &Evidence<String>) -> Evidence<()> {
    match value {
        Ok(text) if !text.is_empty() => Ok(()),
        Ok(_) => Err(Unknown::Missing("evidence digest")),
        Err(reason) => Err(reason.clone()),
    }
}
