use super::{Evidence, Unknown};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Context {
    /// Writer profile, not a capacity measurement identifier.
    pub writer_profile: String,
    /// Exactly the authority installation_id; scope and lineage are independent.
    pub incarnation: String,
    pub scope: String,
    pub lineage: String,
    pub store_prefix: String,
    #[serde(default)]
    pub measurement: Option<MeasurementProfile>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct MeasurementProfile {
    pub measurement_profile_id: String,
    pub capacity_profile_digest: String,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Context");
        d.field("profile", &self.writer_profile)
            .field("incarnation", &self.incarnation)
            .field("scope", &self.scope)
            .field("lineage", &self.lineage)
            .field("store_prefix", &self.store_prefix);
        if let Some(measurement) = &self.measurement {
            d.field("measurement", measurement);
        }
        d.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(in crate::server) struct Nonce([u8; 16]);

impl Nonce {
    pub fn from_bytes(bytes: &[u8]) -> Evidence<Self> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| Unknown::Invalid("nonce must be exactly 16 bytes"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct AttemptKey {
    pub context: Context,
    pub epoch: u64,
    pub writer: String,
    pub nonce: Nonce,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    /// The authority's exact native revision the attempt observed (32
    /// lowercase hex): compared by equality only, never parsed or hashed.
    pub observed_revision: String,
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

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ProvisionalKey {
    pub context: Context,
    pub epoch: u64,
    pub nonce: Nonce,
    pub root: RootLocator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct RestoreBinding {
    /// As [`PreparedBinding::observed_revision`].
    pub observed_revision: String,
    pub observed_etag: String,
    pub base_set: String,
    pub base_digest: String,
    pub base_epoch: u64,
    pub base_sequence: u64,
    pub receipt_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum AttemptEvidence {
    PreparationFailed {
        settled_no_work: Evidence<String>,
    },
    ClaimNotStarted {
        settled_no_work: Evidence<String>,
    },
    ClaimOutcomeUnknown,
    Prepared(RestoreBinding),
    Claimed {
        restore: RestoreBinding,
        writer: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct RegisteredAttempt {
    pub schema: u32,
    pub key: ProvisionalKey,
    pub operation: String,
    pub intent_digest: String,
    pub evidence: AttemptEvidence,
    pub stage: Stage,
    pub no_resume: bool,
    pub effects_settled: Evidence<bool>,
    pub set_ids: Vec<String>,
    pub objects_digest: Evidence<String>,
    pub tombstone_revision: Evidence<u64>,
    pub late_upload: bool,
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
    pub registered: Vec<RegisteredAttempt>,
    pub observations: Vec<RootObservation>,
    pub complete: bool,
}

pub(in crate::server) trait AttemptInventory {
    /// Closed operation intents, retained older operations and exact metadata reconciliation.
    /// Registration must precede allocation; implementations must prohibit late unregistered work.
    fn roster(&self) -> Evidence<Roster>;
}

pub(super) fn validate(roster: &Roster, context: &Context, operation: &str) -> Evidence<()> {
    if !matches!(roster.schema, 1 | 2)
        || (roster.schema == 1 && !roster.registered.is_empty())
        || (roster.schema == 2 && context.measurement.is_none())
        || roster.operation != operation
        || !roster.sealed
        || !roster.complete
    {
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
            || !native_revision(&binding.observed_revision)
            || binding.observed_etag.is_empty()
            || binding.base_set.is_empty()
            || binding.base_epoch > attempt.key.epoch
            || attempt.base_binding.as_ref() != Ok(&binding.base_digest)
            || attempt.prepared_digest.as_ref() != Ok(&binding.receipt_digest)
        {
            return Err(Unknown::Invalid("prepared identity or base binding"));
        }
    }
    for attempt in &roster.registered {
        let key = &attempt.key;
        if attempt.schema != 2
            || &key.context != context
            || !context.valid()
            || !key.root.valid()
            || attempt.operation.is_empty()
            || attempt.intent_digest.is_empty()
            || !nonces.insert(&key.nonce)
            || !roots.insert((&key.root.private_volume, &key.root.generated_child))
        {
            return Err(Unknown::Invalid("registered provisional identity"));
        }
        let restore = match &attempt.evidence {
            AttemptEvidence::Prepared(restore) => Some(restore),
            AttemptEvidence::Claimed { restore, writer } => {
                if writer.is_empty() {
                    return Err(Unknown::Invalid("confirmed writer"));
                }
                Some(restore)
            }
            _ => None,
        };
        if let Some(binding) = restore
            && (!native_revision(&binding.observed_revision)
                || binding.observed_etag.is_empty()
                || binding.base_set.is_empty()
                || binding.base_digest.is_empty()
                || binding.receipt_digest.is_empty()
                || binding.base_epoch > key.epoch)
        {
            return Err(Unknown::Invalid("registered restore binding"));
        }
        if roster
            .observations
            .iter()
            .filter(|o| o.root == key.root)
            .count()
            != 1
        {
            return Err(Unknown::Missing("exact root observation"));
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
        if !roster.attempts.iter().any(|a| a.root == observation.root)
            && !roster
                .registered
                .iter()
                .any(|a| a.key.root == observation.root)
        {
            return Err(Unknown::Invalid("unregistered root"));
        }
    }
    Ok(())
}

impl Context {
    pub fn valid(&self) -> bool {
        [
            &self.writer_profile,
            &self.incarnation,
            &self.scope,
            &self.lineage,
            &self.store_prefix,
        ]
        .iter()
        .all(|s| !s.is_empty())
            && self.measurement.as_ref().is_none_or(|m| {
                !m.measurement_profile_id.is_empty() && !m.capacity_profile_digest.is_empty()
            })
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

/// Slice E ruling D7: the authority's exact native revision is 32 lowercase
/// hex. Its form is checked; it is compared by equality only, never parsed
/// or hashed.
fn native_revision(revision: &str) -> bool {
    revision.len() == 32
        && revision
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
