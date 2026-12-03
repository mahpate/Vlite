//! DD-009 slice E, E1: the transfer suffix's strict, versioned contract:
//! its events, their receipt references and bindings, and the completion
//! the transfer seal binds (design report 8e76c355, 3.1-3.2). Declared by
//! E0; E1 fills it in.

use serde::{Deserialize, Serialize};

pub(in crate::server) const EVENT_SCHEMA: &str = "vlite.transfer-suffix.event.v1";
pub(in crate::server) const MAX_EVENT_BYTES: usize = 64 * 1024;
pub(in crate::server) const MAX_EVENTS: usize = 256;
const MAX_REFERENCES: usize = 128;
const MAX_TEXT: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixIdentity {
    pub tenant: String,
    pub operation_id: String,
    pub phase_two_id: String,
    pub request_digest: String,
    pub target_digest: String,
    pub authority_store_id: String,
    pub authority_prefix: String,
    pub lifecycle_generation: u64,
    pub attempt: String,
    pub fence: u64,
    pub reservation_id: String,
    pub reservation_generation: u64,
    pub transfer_receipt: String,
    pub context_digest: String,
    pub measurement_profile: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ReceiptRef {
    pub locator: String,
    pub digest: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct StartupBinding {
    pub claim: ReceiptRef,
    pub epoch: u64,
    pub writer: String,
    pub nonce: String,
    pub first_head: Option<ReceiptRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct RouteBinding {
    pub receipt: ReceiptRef,
    pub generation: u64,
    pub route_digest: String,
    pub plan_digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct VolumeRoundRef {
    pub volume: String,
    pub round: String,
    pub roster_revision: String,
    pub inventory_revision: String,
    pub dependencies: Vec<ReceiptRef>,
}

fn pending_category<'de, D: serde::Deserializer<'de>>(decoder: D) -> Result<String, D::Error> {
    let category = String::deserialize(decoder)?;
    if category_valid(&category) {
        Ok(category)
    } else {
        Err(serde::de::Error::custom("invalid suffix Pending category"))
    }
}

fn category_valid(category: &str) -> bool {
    matches!(
        category,
        "Missing" | "Unreadable" | "Invalid" | "Changed" | "Persistence" | "Capacity"
    )
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct PendingReason {
    #[serde(deserialize_with = "pending_category")]
    pub category: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct PendingClassification {
    pub rounds: Vec<VolumeRoundRef>,
    pub reasons: Vec<PendingReason>,
    pub evidence: Vec<ReceiptRef>,
    pub unresolved_actions: Vec<ReceiptRef>,
    pub checkpoint: ReceiptRef,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct SuffixCompletion {
    pub schema: String,
    pub identity: SuffixIdentity,
    pub startup: StartupBinding,
    pub admission: ReceiptRef,
    pub route: RouteBinding,
    pub reader_closed: ReceiptRef,
    pub rounds: Vec<VolumeRoundRef>,
    pub quarantines: Vec<ReceiptRef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", deny_unknown_fields)]
pub(in crate::server) enum SuffixEvent {
    LandedBound {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    HandoffConfirmed {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    ClaimObserved {
        identity: SuffixIdentity,
        startup: StartupBinding,
    },
    FirstHeadObserved {
        identity: SuffixIdentity,
        startup: StartupBinding,
    },
    AdmissionConfirmed {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    ReaderPlanPrepared {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    RouteObserved {
        identity: SuffixIdentity,
        route: RouteBinding,
    },
    ReaderClosed {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    RoundClosed {
        identity: SuffixIdentity,
        round: VolumeRoundRef,
    },
    PendingClassification {
        identity: SuffixIdentity,
        pending: PendingClassification,
    },
    QuarantineCommitted {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
    CompletionResolved {
        identity: SuffixIdentity,
        completion: Box<SuffixCompletion>,
    },
    SealPrepared {
        identity: SuffixIdentity,
        receipt: ReceiptRef,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct EventRef {
    pub sequence: u64,
    pub digest: String,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct EventPayload {
    pub schema: String,
    pub reference: EventPosition,
    pub event: SuffixEvent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct EventPosition {
    pub sequence: u64,
    pub parent: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct SuffixLog {
    pub references: Vec<EventRef>,
    pub events: Vec<EventPayload>,
}

pub(in crate::server) fn valid_text(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_TEXT && !value.chars().any(char::is_control)
}

pub(in crate::server) fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl ReceiptRef {
    fn valid(&self) -> bool {
        valid_text(&self.locator) && digest(&self.digest) && valid_text(&self.revision)
    }
}

impl SuffixIdentity {
    pub(in crate::server) fn valid(&self) -> bool {
        [
            &self.tenant,
            &self.operation_id,
            &self.phase_two_id,
            &self.authority_store_id,
            &self.authority_prefix,
            &self.attempt,
            &self.reservation_id,
            &self.measurement_profile,
        ]
        .into_iter()
        .all(|value| valid_text(value))
            && self.attempt.len() <= 128
            && [
                &self.request_digest,
                &self.target_digest,
                &self.transfer_receipt,
                &self.context_digest,
            ]
            .into_iter()
            .all(|value| digest(value))
            && self.lifecycle_generation > 0
            && self.reservation_generation > 0
            && self.fence > 0
    }
}

fn refs_valid(refs: &[ReceiptRef]) -> bool {
    refs.len() <= MAX_REFERENCES && refs.iter().all(ReceiptRef::valid)
}

impl StartupBinding {
    fn valid(&self) -> bool {
        self.claim.valid()
            && self.epoch > 0
            && valid_text(&self.writer)
            && valid_text(&self.nonce)
            && self.first_head.as_ref().is_none_or(ReceiptRef::valid)
    }
}

impl RouteBinding {
    fn valid(&self) -> bool {
        self.receipt.valid()
            && self.generation > 0
            && digest(&self.route_digest)
            && digest(&self.plan_digest)
    }
}

impl VolumeRoundRef {
    fn valid(&self) -> bool {
        valid_text(&self.volume)
            && valid_text(&self.round)
            && valid_text(&self.roster_revision)
            && valid_text(&self.inventory_revision)
            && refs_valid(&self.dependencies)
    }
}

impl SuffixCompletion {
    pub(in crate::server) fn valid(&self) -> bool {
        self.schema == "vlite.transfer-suffix.completion.v1"
            && self.identity.valid()
            && self.startup.valid()
            && self.startup.first_head.is_some()
            && self.admission.valid()
            && self.route.valid()
            && self.reader_closed.valid()
            && !self.rounds.is_empty()
            && self.rounds.len() <= MAX_REFERENCES
            && self.rounds.iter().all(VolumeRoundRef::valid)
            && self.quarantines.len() == self.rounds.len()
            && refs_valid(&self.quarantines)
            && self.rounds.iter().enumerate().all(|(i, round)| {
                self.rounds[..i]
                    .iter()
                    .all(|old| old.volume != round.volume)
            })
    }
}

impl SuffixEvent {
    pub(in crate::server) fn identity(&self) -> &SuffixIdentity {
        match self {
            Self::LandedBound { identity, .. }
            | Self::HandoffConfirmed { identity, .. }
            | Self::ClaimObserved { identity, .. }
            | Self::FirstHeadObserved { identity, .. }
            | Self::AdmissionConfirmed { identity, .. }
            | Self::ReaderPlanPrepared { identity, .. }
            | Self::RouteObserved { identity, .. }
            | Self::ReaderClosed { identity, .. }
            | Self::RoundClosed { identity, .. }
            | Self::PendingClassification { identity, .. }
            | Self::QuarantineCommitted { identity, .. }
            | Self::CompletionResolved { identity, .. }
            | Self::SealPrepared { identity, .. } => identity,
        }
    }

    /// Observations settle existing effects. Preparing work, committing a
    /// classification and progressing towards a terminal are acting paths.
    pub(in crate::server) fn settling(&self) -> bool {
        !matches!(
            self,
            Self::ReaderPlanPrepared { .. }
                | Self::QuarantineCommitted { .. }
                | Self::CompletionResolved { .. }
                | Self::SealPrepared { .. }
        )
    }

    fn valid(&self, identity: &SuffixIdentity) -> bool {
        match self {
            Self::LandedBound { receipt, .. }
            | Self::HandoffConfirmed { receipt, .. }
            | Self::AdmissionConfirmed { receipt, .. }
            | Self::ReaderPlanPrepared { receipt, .. }
            | Self::ReaderClosed { receipt, .. }
            | Self::QuarantineCommitted { receipt, .. }
            | Self::SealPrepared { receipt, .. } => receipt.valid(),
            Self::ClaimObserved { startup, .. } | Self::FirstHeadObserved { startup, .. } => {
                startup.valid()
                    && (!matches!(self, Self::FirstHeadObserved { .. })
                        || startup.first_head.is_some())
            }
            Self::RouteObserved { route, .. } => route.valid(),
            Self::RoundClosed { round, .. } => round.valid(),
            Self::PendingClassification { pending, .. } => {
                !pending.rounds.is_empty()
                    && pending.rounds.len() <= MAX_REFERENCES
                    && pending.rounds.iter().all(VolumeRoundRef::valid)
                    && !pending.reasons.is_empty()
                    && pending.reasons.len() <= MAX_REFERENCES
                    && pending.reasons.iter().all(|reason| {
                        category_valid(&reason.category) && valid_text(&reason.subject)
                    })
                    && refs_valid(&pending.evidence)
                    && refs_valid(&pending.unresolved_actions)
                    && pending.checkpoint.valid()
            }
            Self::CompletionResolved { completion, .. } => {
                completion.valid() && completion.identity == *identity
            }
        }
    }
}

impl EventPayload {
    fn valid(&self) -> bool {
        self.schema == EVENT_SCHEMA
            && self.event.identity().valid()
            && self.event.valid(self.event.identity())
            && self.reference.sequence > 0
            && match &self.reference.parent {
                None => self.reference.sequence == 1,
                Some(parent) => self.reference.sequence > 1 && digest(parent),
            }
    }

    pub(in crate::server) fn encode(&self) -> Result<Vec<u8>, &'static str> {
        if !self.valid() {
            return Err("invalid suffix event");
        }
        let bytes = serde_json::to_vec(self).map_err(|_| "invalid suffix event")?;
        if bytes.len() > MAX_EVENT_BYTES {
            return Err("suffix event exceeds its byte bound");
        }
        Ok(bytes)
    }

    pub(in crate::server) fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_EVENT_BYTES {
            return Err("suffix event exceeds its byte bound");
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| "invalid suffix event")?;
        if !value.valid() {
            return Err("invalid suffix event");
        }
        Ok(value)
    }
}

#[cfg(test)]
#[path = "contract_tests.rs"]
mod tests;
