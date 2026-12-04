//! Resource-local route fencing and immutable, CAS-anchored E4 provenance.
#![allow(dead_code)]

use super::*;
use crate::server::{reader_apply::no_readers, tenant_provisioning::SuffixOwned};

const HISTORY_SCHEMA: &str = "vlite.transfer-route-history/1";
const MAX_LINKS: usize = 256;
const MAX_LINK_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ResourceOwner {
    pub operation_id: String,
    pub lifecycle_generation: u64,
    pub attempt: String,
    pub fence: u64,
}

impl ResourceOwner {
    pub(in crate::server) fn of(owned: &SuffixOwned) -> Self {
        Self {
            operation_id: owned.operation_id().into(),
            lifecycle_generation: owned.lifecycle_generation(),
            attempt: owned.attempt().into(),
            fence: owned.fence_generation(),
        }
    }

    pub(in crate::server) fn follows(&self, previous: Option<&Self>) -> bool {
        !self.attempt.is_empty()
            && self.fence > 0
            && self.lifecycle_generation > 0
            && hex_id(&self.operation_id, 32)
            && previous.is_none_or(|old| {
                self == old
                    || self.lifecycle_generation > old.lifecycle_generation
                    || (self.operation_id == old.operation_id
                        && self.lifecycle_generation == old.lifecycle_generation
                        && self.fence > old.fence)
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RouteFence {
    tenant: String,
    owner: ResourceOwner,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TransferHead {
    tenant: String,
    operation_id: String,
    lifecycle_generation: u64,
    request_digest: String,
    digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    schema: String,
    tenant: String,
    operation_id: String,
    lifecycle_generation: u64,
    request_digest: String,
    previous: Option<String>,
    event: Event,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Reservation {
        expected_route: Option<String>,
        record: Option<Route>,
        permanent_writer_profile: bool,
    },
    Publication {
        route: Route,
        receipt: Receipt,
    },
}

fn changed() -> ApiError {
    lifecycle_error(
        "suffix_resource_changed",
        "the suffix resource or owner changed",
    )
}

fn persistence() -> ApiError {
    unavailable(
        "transfer_provenance_unavailable",
        "retained route provenance could not be verified",
    )
}

impl Objects {
    fn link_name(&self, digest: &str) -> String {
        format!("{}.transfer-history/{digest}.json", self.name)
    }

    fn retain_link(&self, link: &Link) -> Result<String, ApiError> {
        let bytes = serde_json::to_vec(link).map_err(|_| Snapshot::invalid())?;
        if bytes.len() as u64 > MAX_LINK_BYTES {
            return Err(Snapshot::invalid());
        }
        let digest = hex(&Sha256::digest(&bytes));
        let name = self.link_name(&digest);
        match self.store.put(&name, &bytes, Cond::Create) {
            Ok(_) | Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
            Err(_) => return Err(persistence()),
        }
        let read = self
            .store
            .get(&name, MAX_LINK_BYTES)
            .map_err(|_| persistence())?;
        if read.bytes != bytes || read.etag.is_empty() {
            return Err(persistence());
        }
        Ok(digest)
    }

    /// Called only with the preimage read for the eventual control-state CAS.
    pub(super) fn link_transfer_provenance(
        &self,
        current: &Snapshot,
        next: &mut Snapshot,
    ) -> Result<(), ApiError> {
        next.transfer_provenance = current.transfer_provenance.clone();
        next.suffix_fences = current.suffix_fences.clone();
        for entry in &next.lifecycle {
            let Slot::Reserved {
                kind: OperationKind::Transfer,
                operation_id,
                request_digest,
                expected_route,
                receipt,
                ..
            } = &entry.slot
            else {
                continue;
            };
            let newly_reserved = current.lifecycle(&entry.tenant).is_none_or(|old| {
                old.generation != entry.generation
                    || !matches!(&old.slot, Slot::Reserved { operation_id: old_id, .. } if old_id == operation_id)
            });
            let old_head = current.transfer_provenance.iter().find(|head| {
                head.tenant == entry.tenant
                    && head.operation_id == *operation_id
                    && head.lifecycle_generation == entry.generation
                    && head.request_digest == *request_digest
            });
            let event = if newly_reserved {
                // Reservation must not also publish; the preimage is not replaceable.
                if receipt.is_some() {
                    return Err(changed());
                }
                Some(Event::Reservation {
                    expected_route: expected_route.clone(),
                    record: current.record_for(&entry.tenant).cloned(),
                    permanent_writer_profile: next.writer_profile(&entry.tenant).is_some(),
                })
            } else if let Some(receipt) = receipt {
                let old_receipt =
                    current
                        .lifecycle(&entry.tenant)
                        .and_then(|entry| match &entry.slot {
                            Slot::Reserved { receipt, .. } => receipt.as_ref(),
                            _ => None,
                        });
                if old_receipt != Some(receipt) {
                    // Legacy reservations have no authentic genesis; do not backfill.
                    match old_head {
                        Some(_) => {
                            let history = self
                                .no_reader_route_history(
                                    &entry.tenant,
                                    operation_id,
                                    entry.generation,
                                )
                                .map_err(|_| persistence())?;
                            if history.links.len() + 2 > MAX_LINKS {
                                return Err(lifecycle_error(
                                    "transfer_provenance_capacity",
                                    "the retained route history reached its bounded capacity",
                                ));
                            }
                            Some(Event::Publication {
                                route: next.record_for(&entry.tenant).ok_or_else(changed)?.clone(),
                                receipt: receipt.clone(),
                            })
                        }
                        None => None,
                    }
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(event) = event {
                let link = Link {
                    schema: HISTORY_SCHEMA.into(),
                    tenant: entry.tenant.clone(),
                    operation_id: operation_id.clone(),
                    lifecycle_generation: entry.generation,
                    request_digest: request_digest.clone(),
                    previous: if newly_reserved {
                        None
                    } else {
                        old_head.map(|head| head.digest.clone())
                    },
                    event,
                };
                let digest = self.retain_link(&link)?;
                next.transfer_provenance
                    .retain(|head| head.tenant != entry.tenant);
                next.transfer_provenance.push(TransferHead {
                    tenant: entry.tenant.clone(),
                    operation_id: operation_id.clone(),
                    lifecycle_generation: entry.generation,
                    request_digest: request_digest.clone(),
                    digest,
                });
            }
        }
        Ok(())
    }
}

impl Snapshot {
    pub(super) fn valid_suffix_metadata(&self) -> bool {
        let mut heads = std::collections::BTreeSet::new();
        let mut fences = std::collections::BTreeSet::new();
        self.transfer_provenance.len() <= MAX_LIFECYCLE
            && self.suffix_fences.len() <= MAX_LIFECYCLE
            && self.transfer_provenance.iter().all(|head| {
                hex_id(&head.tenant, 32)
                    && hex_id(&head.operation_id, 32)
                    && hex_id(&head.request_digest, 64)
                    && hex_id(&head.digest, 64)
                    && head.lifecycle_generation > 0
                    && heads.insert(&head.tenant)
            })
            && self.suffix_fences.iter().all(|fence| {
                hex_id(&fence.tenant, 32)
                    && fence.owner.follows(None)
                    && fences.insert(&fence.tenant)
            })
    }

    pub(super) fn refuse_unfenced_route_change(&self, next: &Self) -> Result<(), ApiError> {
        for fence in &self.suffix_fences {
            if self.lifecycle(&fence.tenant).is_none_or(|entry| {
                    entry.generation != fence.owner.lifecycle_generation
                        || !matches!(&entry.slot, Slot::Reserved { operation_id, .. } if operation_id == &fence.owner.operation_id)
                }) {
                    continue;
                }
            let receipt = |snapshot: &Self| {
                snapshot
                    .lifecycle(&fence.tenant)
                    .and_then(|entry| match &entry.slot {
                        Slot::Reserved { receipt, .. } => receipt.clone(),
                        _ => None,
                    })
            };
            if next.record_for(&fence.tenant) != self.record_for(&fence.tenant)
                || receipt(next).is_some_and(|next| Some(next) != receipt(self))
            {
                return Err(changed());
            }
        }
        Ok(())
    }
}

impl Objects {
    pub(in crate::server) fn take_over_suffix(
        &self,
        tenant: &str,
        owner: &ResourceOwner,
        now: u64,
        check_owner: impl Fn() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let (current, version) = self.read()?;
        self.check_suffix_slot(&current, tenant, owner)?;
        let previous = current
            .suffix_fences
            .iter()
            .find(|fence| fence.tenant == tenant);
        if !owner.follows(previous.map(|fence| &fence.owner)) {
            return Err(changed());
        }
        if previous.is_some_and(|fence| fence.owner == *owner) {
            check_owner()?;
            return Ok(());
        }
        let mut next = current.clone();
        next.suffix_fences.retain(|fence| fence.tenant != tenant);
        next.suffix_fences.push(RouteFence {
            tenant: tenant.into(),
            owner: owner.clone(),
        });
        let (_, bytes) = next.publish(
            current
                .generation
                .checked_add(1)
                .ok_or_else(Snapshot::invalid)?,
            now,
        )?;
        check_owner()?;
        match self.write(&bytes, Cond::Match(&version)) {
            Ok(()) => {}
            Err(None) => return Err(changed()),
            Err(Some(error)) if error.code == "control_state_indeterminate" => {}
            Err(Some(error)) => return Err(error),
        }
        let (read, _) = self.read()?;
        if !read
            .suffix_fences
            .iter()
            .any(|fence| fence.tenant == tenant && fence.owner == *owner)
        {
            return Err(changed());
        }
        check_owner()
    }

    fn check_suffix_slot(
        &self,
        snapshot: &Snapshot,
        tenant: &str,
        owner: &ResourceOwner,
    ) -> Result<(), ApiError> {
        let index = snapshot.slot_index(tenant, &owner.operation_id)?;
        if snapshot.lifecycle[index].generation != owner.lifecycle_generation
            || !matches!(
                snapshot.lifecycle[index].slot,
                Slot::Reserved {
                    kind: OperationKind::Transfer,
                    cancellation_requested: false,
                    ..
                }
            )
        {
            return Err(changed());
        }
        Ok(())
    }

    /// A single admitted request, never re-ETagged after contention.
    pub(in crate::server) fn publish_suffix_route(
        &self,
        owner: &ResourceOwner,
        plan: &crate::server::failover::operations::phase_two::lifecycle::suffix::driver::RoutePlan,
        now: u64,
        check_owner: impl Fn() -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        let (current, version) = self.read()?;
        self.check_suffix_slot(&current, &plan.tenant, owner)?;
        if plan.operation_id != owner.operation_id
            || plan.lifecycle_generation != owner.lifecycle_generation
            || !current
                .suffix_fences
                .iter()
                .any(|fence| fence.tenant == plan.tenant && fence.owner == *owner)
        {
            return Err(changed());
        }
        let mut next = current.transfer_route(
            &plan.tenant,
            &plan.operation_id,
            plan.lifecycle_generation,
            plan.expected_route.as_deref(),
            &plan.route,
            plan.route_generation,
            &plan.proof_digest,
        )?;
        self.link_transfer_provenance(&current, &mut next)?;
        let (_, bytes) = next.publish(plan.route_generation, now)?;
        check_owner()?;
        match self.write(&bytes, Cond::Match(&version)) {
            Ok(()) => Ok(()),
            Err(None) => Err(lifecycle_error(
                "control_state_generation_mismatch",
                "control state changed before the planned route CAS; replan without retrying this request",
            )),
            Err(Some(error)) => Err(error),
        }
    }

    pub(in crate::server) fn no_reader_route_history(
        &self,
        tenant: &str,
        operation_id: &str,
        lifecycle_generation: u64,
    ) -> no_readers::Result<no_readers::RouteHistory> {
        let unsupported = || no_readers::Outcome::Unsupported {
            reason: "authentic complete reservation and E4 provenance unavailable".into(),
        };
        let (snapshot, version) = self.read().map_err(|_| unsupported())?;
        let entry = snapshot.lifecycle(tenant).ok_or_else(unsupported)?;
        let Slot::Reserved {
            operation_id: held,
            request_digest,
            kind: OperationKind::Transfer,
            receipt,
            ..
        } = &entry.slot
        else {
            return Err(unsupported());
        };
        if held != operation_id || entry.generation != lifecycle_generation {
            return Err(unsupported());
        }
        let head = snapshot
            .transfer_provenance
            .iter()
            .find(|head| {
                head.tenant == tenant
                    && head.operation_id == operation_id
                    && head.lifecycle_generation == lifecycle_generation
                    && head.request_digest == *request_digest
            })
            .ok_or_else(unsupported)?;
        let mut cursor = Some(head.digest.clone());
        let mut links = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut genesis = None;
        while let Some(hash) = cursor {
            if links.len() >= MAX_LINKS || !hex_id(&hash, 64) || !seen.insert(hash.clone()) {
                return Err(unsupported());
            }
            let name = self.link_name(&hash);
            let blob = self
                .store
                .get(&name, MAX_LINK_BYTES)
                .map_err(|_| unsupported())?;
            if hex(&Sha256::digest(&blob.bytes)) != hash || blob.etag.is_empty() {
                return Err(unsupported());
            }
            let link: Link = serde_json::from_slice(&blob.bytes).map_err(|_| unsupported())?;
            if link.schema != HISTORY_SCHEMA
                || link.tenant != tenant
                || link.operation_id != operation_id
                || link.lifecycle_generation != lifecycle_generation
                || link.request_digest != *request_digest
            {
                return Err(unsupported());
            }
            let reference = no_readers::Reference {
                name,
                digest: hash,
                etag: blob.etag,
            };
            match link.event {
                Event::Reservation {
                    expected_route,
                    record,
                    permanent_writer_profile,
                } => {
                    if link.previous.is_some() {
                        return Err(unsupported());
                    }
                    genesis = Some((
                        expected_route,
                        record.map(|route| route_digest(&route)),
                        permanent_writer_profile,
                        reference,
                    ));
                }
                Event::Publication { route, receipt } => {
                    links.push((route, receipt, reference));
                }
            }
            cursor = link.previous;
        }
        let (expected, record, marked, reservation) = genesis.ok_or_else(unsupported)?;
        links.reverse();
        let mut previous = record.clone();
        let mut generation = 0;
        let mut output = Vec::new();
        for (route, slot_receipt, reference) in links {
            if slot_receipt.operation_id != operation_id
                || slot_receipt.request_digest != *request_digest
                || slot_receipt.route_digest != route_digest(&route)
                || slot_receipt.generation <= generation
                || slot_receipt.lineage != route.lineage
                || Some(slot_receipt.epoch) != route.epoch
                || !hex_id(&slot_receipt.proof_digest, 64)
                || route.tenant != tenant
            {
                return Err(unsupported());
            }
            generation = slot_receipt.generation;
            output.push(no_readers::RouteLink {
                previous: previous.clone(),
                route: route.clone(),
                generation,
                operation: operation_id.into(),
                request_digest: request_digest.clone(),
                receipt: reference,
                slot_receipt,
            });
            previous = Some(route_digest(&route));
        }
        if snapshot.record_for(tenant).map(route_digest) != previous
            || receipt.as_ref() != output.last().map(|link| &link.slot_receipt)
            || expected != record
            || snapshot.writer_profile(tenant).is_none()
        {
            return Err(unsupported());
        }
        // Bracket the multi-object traversal with the same authoritative head.
        let observation = self
            .store
            .get(&self.name, MAX_BYTES)
            .map_err(|_| unsupported())?;
        if observation.etag != version {
            return Err(unsupported());
        }
        Ok(no_readers::RouteHistory {
            tenant: tenant.into(),
            expected_route_at_reservation: expected,
            record_at_reservation: record,
            permanent_writer_profile: marked,
            reservation,
            current: previous,
            links: output,
            observation: no_readers::Reference {
                name: self.name.clone(),
                digest: hex(&Sha256::digest(&observation.bytes)),
                etag: version,
            },
        })
    }

    #[cfg(test)]
    pub(in crate::server) fn suffix_azurite_for_test() -> (Arc<dyn ObjectStore>, String) {
        use crate::server::cloud_backup::{AuthMode, Target, azure};
        use base64::Engine as _;
        let endpoint =
            std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("local Azurite endpoint");
        assert!(
            endpoint.starts_with("http://127.0.0.1:"),
            "loopback emulator only"
        );
        let container = std::env::var("VLITE_AZURITE_E7_CONTAINER")
            .expect("pre-created disposable emulator container");
        let prefix = format!(
            "e7-r/{}/{}/",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let target = Target {
            account: "devstoreaccount1".into(),
            container,
            coordination_container: None,
            prefix,
            endpoint: Some(endpoint),
            auth: AuthMode::EmulatorSharedKey,
            client_id: None,
        };
        // Azurite's published development key, not a production credential.
        let key = base64::prelude::BASE64_STANDARD.decode(
            "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
        ).unwrap();
        azure::connect_with(&target, Some(key), azure::IdentitySource::Imds)
            .unwrap()
            .coordination()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{cloud_backup::fake::Memory, tenant_provisioning::landed_fixture::Landed};

    #[test]
    fn reservation_retains_authentic_unrouted_genesis() {
        let lab = Landed::new();
        let history = lab.objects().no_reader_route_history(
            &lab.intent().tenant_id,
            &lab.intent().operation_id,
            1,
        );
        assert!(
            history.is_ok(),
            "an atomic unrouted reservation must retain its genesis"
        );
        let history = history.unwrap();
        assert!(history.links.is_empty());
        assert!(history.current.is_none());
        assert!(history.record_at_reservation.is_none());
        assert!(history.permanent_writer_profile);
    }

    #[test]
    fn missing_legacy_history_is_unsupported() {
        let objects = Objects::new(Arc::new(Memory::default()), "control-state.json");
        assert!(matches!(
            objects.no_reader_route_history(&"0".repeat(32), &"1".repeat(32), 1),
            Err(no_readers::Outcome::Unsupported { .. })
        ));
    }

    fn unreserved() -> (Arc<Memory>, Objects, String, String) {
        let lab = Landed::new();
        let mut snapshot = lab.objects().read().unwrap().0;
        snapshot.lifecycle.clear();
        snapshot.transfer_provenance.clear();
        snapshot.suffix_fences.clear();
        let memory = Arc::new(Memory::default());
        let objects = Objects::new(memory.clone(), "state");
        objects.create(snapshot, 1).unwrap();
        (
            memory,
            objects,
            lab.intent().tenant_id.clone(),
            "2".repeat(32),
        )
    }

    #[test]
    fn provenance_reservation_crash_before_and_after_head_cas() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        for fault in [Fault::Before, Fault::After] {
            let (memory, objects, tenant, operation) = unreserved();
            memory.fault(Op::Put, "state", fault, 1, 1);
            assert!(
                objects
                    .update(2, |snapshot| snapshot.reserve(
                        &tenant,
                        &operation,
                        OperationKind::Transfer,
                        &"3".repeat(64),
                    ))
                    .is_err()
            );
            let history = objects.no_reader_route_history(&tenant, &operation, 1);
            assert_eq!(history.is_ok(), fault == Fault::After);
            assert!(
                memory
                    .names()
                    .iter()
                    .any(|name| name.starts_with("state.transfer-history/"))
            );
            if fault == Fault::Before {
                // The orphan is retained but grants nothing; the same reservation can be retried.
                objects
                    .update(2, |snapshot| {
                        snapshot.reserve(
                            &tenant,
                            &operation,
                            OperationKind::Transfer,
                            &"3".repeat(64),
                        )
                    })
                    .unwrap();
                assert!(
                    objects
                        .no_reader_route_history(&tenant, &operation, 1)
                        .is_ok()
                );
            }
        }
    }

    #[test]
    fn provenance_missing_or_unknown_ancillary_record_is_unsupported() {
        for corrupt in [false, true] {
            let lab = Landed::new();
            let history = lab
                .objects()
                .no_reader_route_history(&lab.intent().tenant_id, &lab.intent().operation_id, 1)
                .unwrap();
            if corrupt {
                let mut value: serde_json::Value =
                    serde_json::from_slice(&lab.memory().raw(&history.reservation.name).unwrap())
                        .unwrap();
                value["unknown_ancillary"] = true.into();
                lab.memory().set_raw(
                    &history.reservation.name,
                    &serde_json::to_vec(&value).unwrap(),
                );
            } else {
                lab.memory().remove(&history.reservation.name);
            }
            assert!(matches!(
                lab.objects().no_reader_route_history(
                    &lab.intent().tenant_id,
                    &lab.intent().operation_id,
                    1
                ),
                Err(no_readers::Outcome::Unsupported { .. })
            ));
        }
    }

    #[test]
    fn provenance_legacy_snapshot_bytes_stay_identical_without_a_backfill() {
        let (memory, objects, tenant, _) = unreserved();
        let legacy = memory.raw("state").unwrap();
        let value: serde_json::Value = serde_json::from_slice(&legacy).unwrap();
        assert!(value.get("transfer_provenance").is_none());
        assert!(value.get("suffix_fences").is_none());
        assert_eq!(
            serde_json::to_vec(&Snapshot::parse(&legacy).unwrap()).unwrap(),
            legacy
        );
        assert!(
            objects
                .no_reader_route_history(&tenant, &"2".repeat(32), 1)
                .is_err()
        );
        assert_eq!(memory.raw("state").unwrap(), legacy);
    }
}
