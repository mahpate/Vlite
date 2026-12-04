//! Evidence-only, in-place quarantine. No storage or authority mutation capability.
// H-Integrator owns production adapters and wiring; this module is not called yet.
#![cfg_attr(not(test), allow(dead_code))]

#[cfg(test)]
mod contract_tests;
mod inventory;
// DD-009 E7 packet V: the production classification and round sources.
pub(super) mod production;
pub(super) mod records;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) use inventory::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) enum Unknown {
    Missing(&'static str),
    Unreadable(&'static str),
    Invalid(&'static str),
    Changed,
    Persistence,
    Capacity,
}

impl<'de> Deserialize<'de> for Unknown {
    fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(serde::de::Error::custom(
            "incomplete evidence is not a classification",
        ))
    }
}

pub(super) type Evidence<T> = Result<T, Unknown>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authority {
    pub context: Context,
    pub attempt: AttemptKey,
    pub epoch: u64,
    pub writer: String,
    pub head: String,
    pub base: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ProtectionKind {
    Reader,
    Restore,
    Operation,
    LegalHold,
    NewestVerified,
    PassingBaseline,
    Manifest,
    Segment,
    ReaderReplacement,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Protection {
    pub set: String,
    pub kind: ProtectionKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Dependencies {
    pub authority_etag: String,
    pub roster_revision: u64,
    pub pin_revision: u64,
    pub upload_revision: u64,
    pub process_revision: u64,
    pub lifecycle_revision: u64,
    pub capacity_revision: u64,
    pub operation_digest: String,
    pub inventory_digest: String,
    pub evidence_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lifecycle {
    pub context: Context,
    pub operation: String,
    pub generation: u64,
    pub owner: String,
    pub fence: u64,
    pub reservation: String,
    pub reservation_generation: u64,
    pub transfer_digest: String,
    pub successor: AttemptKey,
    pub successor_head: String,
    pub reader: ReaderRequirement,
    pub round: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ReaderRequirement {
    Handoff(String),
    NoReadersRequired(String),
}

pub(super) trait AuthorityView {
    fn authority(&self) -> Evidence<Authority>;
    /// Trusted coherent dependency vector, including current full lifecycle ownership.
    /// Every read must validate coverage/bindings, not return cached revision labels.
    fn dependencies(&self) -> Evidence<Dependencies>;
}

pub(super) trait ProtectionView {
    /// Complete references, including manifest/segment and replacement references.
    fn protections(&self) -> Evidence<Vec<Protection>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OwnerWitness {
    Active,
    OpenButIsolated,
    Closed,
}

pub(super) trait ProcessWitness {
    fn owner(&self, key: &AttemptKey) -> Evidence<OwnerWitness>;
    fn provisional_owner(&self, _: &ProvisionalKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing("provisional process witness"))
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CapacitySample {
    pub writer_profile: String,
    pub volume: String,
    pub used: u64,
    pub reserved: u64,
    pub overhead: u64,
    pub budget: u64,
    pub available_bytes: u64,
    pub available_inodes: u64,
    pub reserved_inodes: u64,
    pub free_reserve: u64,
    pub revision: u64,
    #[serde(default)]
    pub measurement: Option<MeasurementProfile>,
}

impl std::fmt::Debug for CapacitySample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("CapacitySample");
        d.field("profile", &self.writer_profile)
            .field("volume", &self.volume)
            .field("used", &self.used)
            .field("reserved", &self.reserved)
            .field("overhead", &self.overhead)
            .field("budget", &self.budget)
            .field("available_bytes", &self.available_bytes)
            .field("available_inodes", &self.available_inodes)
            .field("reserved_inodes", &self.reserved_inodes)
            .field("free_reserve", &self.free_reserve)
            .field("revision", &self.revision);
        if let Some(measurement) = &self.measurement {
            d.field("measurement", measurement);
        }
        d.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Peak {
    pub additional_bytes: u64,
    pub inodes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reservation {
    pub id: String,
    pub sample_revision: u64,
    pub peak: Peak,
}

pub(super) trait CapacityReservation {
    fn sample(&self) -> Evidence<CapacitySample>;
    /// Atomically recheck this exact sample and charge peak, or refuse.
    fn reserve_atomic(&self, sample: &CapacitySample, peak: &Peak) -> Evidence<Reservation>;
}

pub(super) fn reserve(
    port: &impl CapacityReservation,
    context: &Context,
    volume: &str,
    peak: Peak,
) -> Evidence<Reservation> {
    let sample = port.sample()?;
    if !context.valid() || sample.measurement != context.measurement {
        return Err(Unknown::Capacity);
    }
    check_capacity(&sample, &context.writer_profile, volume, &peak)?;
    let reservation = port.reserve_atomic(&sample, &peak)?;
    if reservation.id.is_empty()
        || reservation.sample_revision != sample.revision
        || reservation.peak != peak
    {
        return Err(Unknown::Invalid("atomic reservation binding"));
    }
    Ok(reservation)
}

fn check_capacity(
    sample: &CapacitySample,
    profile: &str,
    volume: &str,
    peak: &Peak,
) -> Evidence<()> {
    let total = sample
        .used
        .checked_add(sample.reserved)
        .and_then(|v| v.checked_add(peak.additional_bytes))
        .and_then(|v| v.checked_add(sample.overhead))
        .ok_or(Unknown::Capacity)?;
    let free_required = sample
        .reserved
        .checked_add(peak.additional_bytes)
        .and_then(|v| v.checked_add(sample.free_reserve))
        .ok_or(Unknown::Capacity)?;
    let inodes = sample
        .reserved_inodes
        .checked_add(peak.inodes)
        .ok_or(Unknown::Capacity)?;
    if profile.is_empty()
        || volume.is_empty()
        || sample.writer_profile != profile
        || sample.volume != volume
        || sample.revision == 0
        || total > sample.budget
        || free_required > sample.available_bytes
        || inodes > sample.available_inodes
    {
        return Err(Unknown::Capacity);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Disposition {
    Live,
    Quarantined,
    Unknown,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Item {
    pub key: Option<AttemptKey>,
    pub root: RootLocator,
    pub set_ids: Vec<String>,
    pub evidence_digest: [u8; 32],
    pub disposition: Disposition,
    pub would_be_eligible: bool,
    pub reasons: Vec<Unknown>,
    pub protections: Vec<ProtectionKind>,
    pub charged_bytes: Evidence<u64>,
    pub cleanup_debt: bool,
    pub exclusions: Vec<Exclusion>,
    #[serde(default)]
    pub provisional: Option<ProvisionalKey>,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Item");
        d.field("key", &self.key)
            .field("root", &self.root)
            .field("set_ids", &self.set_ids)
            .field("evidence_digest", &self.evidence_digest)
            .field("disposition", &self.disposition)
            .field("would_be_eligible", &self.would_be_eligible)
            .field("reasons", &self.reasons)
            .field("protections", &self.protections)
            .field("charged_bytes", &self.charged_bytes)
            .field("cleanup_debt", &self.cleanup_debt)
            .field("exclusions", &self.exclusions);
        if let Some(provisional) = &self.provisional {
            d.field("provisional", provisional);
        }
        d.finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Exclusion {
    CurrentClaim,
    Head,
    Base,
    EpochNotRetired,
    OwnerNotClosed,
    LateUpload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Classification {
    pub schema: u32,
    pub lifecycle: Lifecycle,
    pub authority: Authority,
    pub protections: Vec<Protection>,
    pub dependencies: Dependencies,
    pub capacity: CapacitySample,
    pub items: Vec<Item>,
    pub mode: String,
    pub destructive_effects: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct StoredClassification {
    pub revision: u64,
    pub digest: [u8; 32],
    pub classification: Classification,
}

pub(super) trait DurableRecordStore {
    /// Append immutable no-resume dispositions and classification atomically.
    fn append(&self, record: &Classification, digest: [u8; 32]) -> Evidence<()>;
    fn read_back(&self, digest: [u8; 32]) -> Evidence<StoredClassification>;
}

#[derive(Debug)]
pub(super) struct QuarantineReceipt {
    record: Box<StoredClassification>,
}

impl QuarantineReceipt {
    pub fn record(&self) -> &StoredClassification {
        &self.record
    }
}

#[derive(Debug)]
pub(super) enum Completion {
    PendingClassification(Vec<Unknown>),
    Complete(QuarantineReceipt),
}

#[derive(Debug)]
pub(super) struct Assessment {
    pub items: Vec<Item>,
    pub completion: Completion,
    pub destructive_effects: u64,
}

pub(super) struct Ports<'a, I, A, P, W, C, D> {
    pub inventory: &'a I,
    pub authority: &'a A,
    pub protection: &'a P,
    pub witness: &'a W,
    pub capacity: &'a C,
    pub records: &'a D,
}

pub(super) fn assess(
    lifecycle: &Lifecycle,
    ports: Ports<
        '_,
        impl AttemptInventory,
        impl AuthorityView,
        impl ProtectionView,
        impl ProcessWitness,
        impl CapacityReservation,
        impl DurableRecordStore,
    >,
) -> Assessment {
    let mut errors = Vec::new();
    let dependencies = observe(ports.authority.dependencies(), &mut errors);
    let roster = observe(ports.inventory.roster(), &mut errors);
    let authority = observe(ports.authority.authority(), &mut errors);
    let protections = observe(ports.protection.protections(), &mut errors);
    let capacity = observe(ports.capacity.sample(), &mut errors);

    if !valid_lifecycle(lifecycle) {
        errors.push(Unknown::Invalid("lifecycle binding"));
    }
    if let Some(authority) = &authority
        && (authority.context != lifecycle.context
            || authority.attempt != lifecycle.successor
            || authority.epoch != lifecycle.successor.epoch
            || authority.writer != lifecycle.successor.writer
            || authority.head != lifecycle.successor_head
            || authority.base.is_empty())
    {
        errors.push(Unknown::Invalid("successor authority binding"));
    }
    if let Some(dependencies) = &dependencies {
        if dependencies.authority_etag.is_empty()
            || dependencies.inventory_digest.is_empty()
            || dependencies.evidence_digest.is_empty()
            || dependencies.operation_digest.is_empty()
            || [
                dependencies.roster_revision,
                dependencies.pin_revision,
                dependencies.upload_revision,
                dependencies.process_revision,
                dependencies.lifecycle_revision,
                dependencies.capacity_revision,
            ]
            .contains(&0)
        {
            errors.push(Unknown::Missing("dependency evidence"));
        }
        if let Some(roster) = &roster
            && dependencies.roster_revision != roster.revision
        {
            errors.push(Unknown::Changed);
        }
        if let Some(capacity) = &capacity
            && dependencies.capacity_revision != capacity.revision
        {
            errors.push(Unknown::Changed);
        }
    }
    let mut items = Vec::new();
    if let Some(roster) = &roster {
        observe(
            validate(roster, &lifecycle.context, &lifecycle.operation),
            &mut errors,
        );
        for attempt in &roster.attempts {
            let observation = roster.observations.iter().find(|o| o.root == attempt.root);
            let owner = ports.witness.owner(&attempt.key);
            items.push(classify(
                attempt,
                observation,
                authority.as_ref(),
                protections.as_deref(),
                owner,
            ));
        }
        for attempt in &roster.registered {
            let observation = roster
                .observations
                .iter()
                .find(|o| o.root == attempt.key.root);
            items.push(classify_registered(
                attempt,
                observation,
                authority.as_ref(),
                protections.as_deref(),
                ports.witness,
            ));
        }
        for observation in &roster.observations {
            if !roster.attempts.iter().any(|a| a.root == observation.root)
                && !roster
                    .registered
                    .iter()
                    .any(|a| a.key.root == observation.root)
            {
                items.push(Item {
                    key: None,
                    root: observation.root.clone(),
                    set_ids: Vec::new(),
                    evidence_digest: Sha256::digest(format!("root-v1:{observation:?}")).into(),
                    disposition: Disposition::Unknown,
                    would_be_eligible: false,
                    reasons: vec![Unknown::Invalid("unregistered root")],
                    protections: Vec::new(),
                    charged_bytes: observation.allocated_bytes.clone(),
                    cleanup_debt: false,
                    exclusions: Vec::new(),
                    provisional: None,
                });
            }
        }
    }
    if let Some(capacity) = &capacity {
        if capacity.measurement != lifecycle.context.measurement {
            errors.push(Unknown::Invalid("capacity measurement binding"));
        }
        observe(
            check_capacity(
                capacity,
                &lifecycle.context.writer_profile,
                &capacity.volume,
                &Peak {
                    additional_bytes: 0,
                    inodes: 0,
                },
            ),
            &mut errors,
        );
        let mut charged = Some(0u64);
        for item in &items {
            if item.root.private_volume != capacity.volume {
                errors.push(Unknown::Invalid("capacity volume"));
            }
            match item.charged_bytes {
                Ok(bytes) => charged = charged.and_then(|n| n.checked_add(bytes)),
                Err(ref reason) => errors.push(reason.clone()),
            }
        }
        if !matches!(charged, Some(n) if n <= capacity.used) {
            errors.push(Unknown::Invalid("allocated bytes not fully charged"));
        }
    }
    for item in &items {
        errors.extend(item.reasons.clone());
    }
    if let Some(expected) = &dependencies {
        observe(revalidate(ports.authority, expected), &mut errors);
    }

    let completion = if errors.is_empty() {
        match (dependencies, capacity, authority, protections) {
            (Some(dependencies), Some(capacity), Some(authority), Some(protections)) => {
                let record = Classification {
                    schema: if lifecycle.context.measurement.is_some()
                        || roster.as_ref().is_some_and(|r| r.schema == 2)
                    {
                        2
                    } else {
                        1
                    },
                    lifecycle: lifecycle.clone(),
                    authority,
                    protections,
                    dependencies,
                    capacity,
                    items: items.clone(),
                    mode: "quarantine_only".into(),
                    destructive_effects: 0,
                };
                match seal(&record, ports.records, ports.authority) {
                    Ok(receipt) => Completion::Complete(receipt),
                    Err(reason) => {
                        errors.push(reason);
                        Completion::PendingClassification(errors.clone())
                    }
                }
            }
            _ => {
                errors.push(Unknown::Missing("classification evidence"));
                Completion::PendingClassification(errors.clone())
            }
        }
    } else {
        Completion::PendingClassification(errors.clone())
    };
    if !errors.is_empty() {
        for item in &mut items {
            item.would_be_eligible = false;
            item.reasons.extend(errors.iter().cloned());
            item.reasons.dedup();
        }
    }
    Assessment {
        items,
        completion,
        destructive_effects: 0,
    }
}

fn observe<T>(evidence: Evidence<T>, errors: &mut Vec<Unknown>) -> Option<T> {
    match evidence {
        Ok(value) => Some(value),
        Err(reason) => {
            errors.push(reason);
            None
        }
    }
}

fn valid_lifecycle(lifecycle: &Lifecycle) -> bool {
    let reader = match &lifecycle.reader {
        ReaderRequirement::Handoff(digest) | ReaderRequirement::NoReadersRequired(digest) => digest,
    };
    lifecycle.context.valid()
        && lifecycle.successor.context == lifecycle.context
        && !lifecycle.successor.writer.is_empty()
        && lifecycle.generation > 0
        && lifecycle.fence > 0
        && lifecycle.reservation_generation > 0
        && [
            &lifecycle.operation,
            &lifecycle.owner,
            &lifecycle.reservation,
            &lifecycle.transfer_digest,
            &lifecycle.successor_head,
            &lifecycle.round,
            reader,
        ]
        .iter()
        .all(|s| !s.is_empty())
}

fn classify(
    attempt: &Attempt,
    observation: Option<&RootObservation>,
    authority: Option<&Authority>,
    protections: Option<&[Protection]>,
    owner: Evidence<OwnerWitness>,
) -> Item {
    let mut reasons = Vec::new();
    let mut exclusions = Vec::new();
    // Evidence encodings v3 (unmeasured) and v4 (measured) carry the exact
    // native observed revision (slice E ruling D7). v1 and v2 carried it as
    // a number; digests recorded under them stay as recorded.
    let version = if attempt.key.context.measurement.is_some() {
        4
    } else {
        3
    };
    let evidence_digest = Sha256::digest(format!(
        "attempt-v{version}:{attempt:?}:{observation:?}:{owner:?}"
    ))
    .into();
    let owner = observe(owner, &mut reasons);
    let charged_bytes = match observation {
        Some(observation) => {
            if observation.provenance != Provenance::ExactPrivateChild {
                reasons.push(Unknown::Invalid("provenance"));
            }
            observation.allocated_bytes.clone()
        }
        None => Err(Unknown::Missing("root; platform disposal unverified")),
    };
    observe(nonempty(&attempt.prepared_digest), &mut reasons);
    observe(nonempty(&attempt.base_binding), &mut reasons);
    observe(nonempty(&attempt.objects_digest), &mut reasons);
    observe(attempt.tombstone_revision.clone(), &mut reasons);
    if attempt.effects_settled != Ok(true) {
        reasons.push(match &attempt.effects_settled {
            Err(reason) => reason.clone(),
            Ok(_) => Unknown::Missing("unresolved mutating work"),
        });
    }
    if matches!(attempt.claim, Claim::Pending | Claim::Unknown) {
        reasons.push(Unknown::Missing("claim readback"));
    }
    let current =
        authority.is_some_and(|a| a.context == attempt.key.context && a.attempt == attempt.key);
    let disposition = if attempt.no_resume {
        Disposition::Quarantined
    } else if current
        && matches!(attempt.claim, Claim::Applied)
        && owner == Some(OwnerWitness::Active)
    {
        exclusions.push(Exclusion::CurrentClaim);
        Disposition::Live
    } else {
        reasons.push(Unknown::Missing("permanent no-resume acknowledgement"));
        Disposition::Unknown
    };
    if attempt.stage != Stage::Disposed && disposition != Disposition::Live {
        reasons.push(Unknown::Missing("terminal attempt disposition"));
    }
    let mut protected = Vec::new();
    if let Some(protections) = protections {
        for protection in protections {
            if attempt.set_ids.contains(&protection.set) {
                protected.push(protection.kind.clone());
            }
        }
    }
    if let Some(authority) = authority {
        if attempt.set_ids.contains(&authority.head) {
            exclusions.push(Exclusion::Head);
        }
        if attempt.set_ids.contains(&authority.base) {
            exclusions.push(Exclusion::Base);
        }
        if attempt.key.epoch >= authority.epoch {
            exclusions.push(Exclusion::EpochNotRetired);
        }
    }
    if owner != Some(OwnerWitness::Closed) {
        exclusions.push(Exclusion::OwnerNotClosed);
        if owner == Some(OwnerWitness::Active) && disposition != Disposition::Live {
            reasons.push(Unknown::Invalid("active owner not isolated"));
        }
    }
    if attempt.late_upload {
        exclusions.push(Exclusion::LateUpload);
    }
    let would_be_eligible = disposition == Disposition::Quarantined
        && authority.is_some()
        && protections.is_some()
        && reasons.is_empty()
        && exclusions.is_empty()
        && protected.is_empty();
    Item {
        key: Some(attempt.key.clone()),
        root: attempt.root.clone(),
        set_ids: attempt.set_ids.clone(),
        evidence_digest,
        disposition,
        would_be_eligible,
        reasons,
        protections: protected,
        charged_bytes,
        cleanup_debt: attempt.late_upload,
        exclusions,
        provisional: None,
    }
}

fn revalidate(authority: &impl AuthorityView, expected: &Dependencies) -> Evidence<()> {
    if authority.dependencies()? != *expected {
        return Err(Unknown::Changed);
    }
    Ok(())
}

fn classify_registered(
    attempt: &RegisteredAttempt,
    observation: Option<&RootObservation>,
    authority: Option<&Authority>,
    protections: Option<&[Protection]>,
    witness: &impl ProcessWitness,
) -> Item {
    let key = match &attempt.evidence {
        AttemptEvidence::Claimed { writer, .. } => Some(AttemptKey {
            context: attempt.key.context.clone(),
            epoch: attempt.key.epoch,
            nonce: attempt.key.nonce.clone(),
            writer: writer.clone(),
        }),
        _ => None,
    };
    let mut reasons = Vec::new();
    let owner = observe(
        match &key {
            Some(key) => witness.owner(key),
            None => witness.provisional_owner(&attempt.key),
        },
        &mut reasons,
    );
    match &attempt.evidence {
        AttemptEvidence::PreparationFailed { settled_no_work }
        | AttemptEvidence::ClaimNotStarted { settled_no_work } => {
            observe(nonempty(settled_no_work), &mut reasons);
        }
        AttemptEvidence::ClaimOutcomeUnknown => reasons.push(Unknown::Missing("claim readback")),
        _ => {}
    }
    if attempt.effects_settled != Ok(true) {
        reasons.push(Unknown::Missing("unresolved mutating work"));
    }
    observe(nonempty(&attempt.objects_digest), &mut reasons);
    if !matches!(attempt.tombstone_revision, Ok(n) if n > 0) {
        reasons.push(Unknown::Missing("no-resume history"));
    }
    let charged_bytes = match observation {
        Some(o) => {
            if o.provenance != Provenance::ExactPrivateChild {
                reasons.push(Unknown::Invalid("provenance"));
            }
            o.allocated_bytes.clone()
        }
        None => Err(Unknown::Missing("root; platform disposal unverified")),
    };
    let mut exclusions = Vec::new();
    let disposition = if attempt.no_resume {
        Disposition::Quarantined
    } else if key
        .as_ref()
        .is_some_and(|key| authority.is_some_and(|a| a.attempt == *key))
        && owner == Some(OwnerWitness::Active)
    {
        exclusions.push(Exclusion::CurrentClaim);
        Disposition::Live
    } else {
        reasons.push(Unknown::Missing("permanent no-resume acknowledgement"));
        Disposition::Unknown
    };
    if attempt.stage != Stage::Disposed && disposition != Disposition::Live {
        reasons.push(Unknown::Missing("terminal attempt disposition"));
    }
    let protected = protections
        .unwrap_or_default()
        .iter()
        .filter(|p| attempt.set_ids.contains(&p.set))
        .map(|p| p.kind.clone())
        .collect::<Vec<_>>();
    if let Some(a) = authority {
        if attempt.set_ids.contains(&a.head) {
            exclusions.push(Exclusion::Head);
        }
        if attempt.set_ids.contains(&a.base) {
            exclusions.push(Exclusion::Base);
        }
        if attempt.key.epoch >= a.epoch {
            exclusions.push(Exclusion::EpochNotRetired);
        }
    }
    if owner != Some(OwnerWitness::Closed) {
        exclusions.push(Exclusion::OwnerNotClosed);
        if owner == Some(OwnerWitness::Active) && disposition != Disposition::Live {
            reasons.push(Unknown::Invalid("active owner not isolated"));
        }
    }
    if attempt.late_upload {
        exclusions.push(Exclusion::LateUpload);
    }
    Item {
        key,
        provisional: Some(attempt.key.clone()),
        root: attempt.key.root.clone(),
        set_ids: attempt.set_ids.clone(),
        evidence_digest: Sha256::digest(format!(
            "attempt-v4:{attempt:?}:{observation:?}:{owner:?}"
        ))
        .into(),
        would_be_eligible: disposition == Disposition::Quarantined
            && authority.is_some()
            && protections.is_some()
            && reasons.is_empty()
            && exclusions.is_empty()
            && protected.is_empty(),
        disposition,
        reasons,
        protections: protected,
        charged_bytes,
        cleanup_debt: attempt.late_upload,
        exclusions,
    }
}

fn seal(
    record: &Classification,
    records: &impl DurableRecordStore,
    authority: &impl AuthorityView,
) -> Evidence<QuarantineReceipt> {
    let digest = digest(record);
    // A lost append response is recoverable only through exact durable readback.
    let append = records.append(record, digest);
    let persisted = records.read_back(digest)?;
    if persisted.revision == 0 || persisted.digest != digest || persisted.classification != *record
    {
        return Err(Unknown::Persistence);
    }
    if let Err(reason) = append {
        // Exact readback above proves that this particular append committed.
        if reason != Unknown::Persistence {
            return Err(reason);
        }
    }
    revalidate(authority, &record.dependencies)?;
    Ok(QuarantineReceipt {
        record: Box::new(persisted),
    })
}

fn digest(record: &Classification) -> [u8; 32] {
    // Internal v1 encoding: fixed field order, escaped strings, no unordered maps.
    // Changing these types requires a new encoding version, not reinterpretation of history.
    if record.schema == 1 {
        Sha256::digest(format!("dd009-s6-v1:{record:?}").as_bytes()).into()
    } else {
        Sha256::digest(format!("dd009-s6-v2:{record:?}").as_bytes()).into()
    }
}
