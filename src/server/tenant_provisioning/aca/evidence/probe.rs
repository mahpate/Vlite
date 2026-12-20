//! Correlation only. A match never issues a lease or proves complete coverage.
use super::*;
use crate::server::{cloud_backup, reader_apply, reader_staleness as stamp};
use axum::http::{HeaderMap, StatusCode};
use cloud_backup::ReaderPin;

impl Request {
    pub(super) fn challenge(&self) -> String {
        cloud_backup::sha_hex(self.nonce())
    }

    /// One bounded sweep. A duplicate reply cannot cover a missing replica;
    /// retry the whole observation with a new nonce rather than mixing sweeps.
    pub(in crate::server::tenant_provisioning) fn probe_fleet(
        &self,
        fleet: &PlatformFleet,
        sets: &Sets,
        mut get: impl FnMut(&str) -> Result<(StatusCode, HeaderMap), ApiError>,
    ) -> Result<(authority::Record, Vec<ReplicaStatus>), ApiError> {
        let started = monotonic().ok_or_else(unproven)?;
        let count = fleet.replicas.len();
        if !(1..=cloud_backup::MAX_PINS).contains(&count)
            || !fleet.app.eq_ignore_ascii_case(self.binding.app())
            || sets.coordination().1 != self.binding.archive.prefix
        {
            return Err(unproven());
        }
        let authority = || sets.read_authority()?.ok_or_else(unproven);
        let before = authority()?;
        let record = &before.record;
        let head = record.head.as_ref().ok_or_else(unproven)?;
        if before.etag.trim().is_empty()
            || record.phase != authority::Phase::Serving
            || Some(record.epoch) != self.binding.epoch
            || record.lineage != cloud_backup::lineage_hex(self.binding.lineage)
        {
            return Err(unproven());
        }
        let pins = sets.reader_pin_snapshot(&head.set_id)?;
        if pins.len() != count {
            return Err(unproven());
        }
        let challenge = self.challenge();
        let mut responders = BTreeSet::new();
        let mut replicas = Vec::with_capacity(count);
        // An ingress may repeat a backend. Bound the work without assuming
        // a distribution or letting a duplicate renew the first observation.
        for _ in 0..count * 6 {
            let (status, headers) = get(&challenge)?;
            let replica = self.check_probe(fleet, record, &pins, status, &headers)?;
            if responders.insert(replica.replica.clone()) {
                replicas.push(replica);
            }
            within_bounds(&replicas, Some(started))?;
            if responders.len() == count {
                break;
            }
        }
        if responders.len() != count
            || pins != sets.reader_pin_snapshot(&head.set_id)?
            || before != authority()?
        {
            return Err(unproven());
        }
        within_bounds(&replicas, Some(started))?;
        Ok((before.record, replicas))
    }

    /// Match one authenticated response against independent inventory, pin
    /// readback and authority. Never infer the responder from the URL.
    pub(super) fn check_probe(
        &self,
        fleet: &PlatformFleet,
        record: &authority::Record,
        pins: &[ReaderPin],
        status: StatusCode,
        headers: &HeaderMap,
    ) -> Result<ReplicaStatus, ApiError> {
        let binding = &self.binding;
        let head = record.head.as_ref().ok_or_else(unproven)?;
        let text = |name: &str| stamp::single(headers, name).ok_or_else(unproven);
        let number = |name| {
            let raw = text(name)?;
            let value = raw.parse::<u64>().map_err(|_| unproven())?;
            (value.to_string() == raw)
                .then_some(value)
                .ok_or_else(unproven)
        };
        let age_ms = number("x-vlite-applied-age-ms")?;
        let bound_ms = binding.staleness_bound_ms;
        if status != StatusCode::OK
            || !fleet.app.eq_ignore_ascii_case(binding.app())
            || record.validate().is_err()
            || record.phase != authority::Phase::Serving
            || Some(record.epoch) != binding.epoch
            || record.lineage != cloud_backup::lineage_hex(binding.lineage)
            || text("x-vlite-lineage")? != record.lineage
            || number("x-vlite-epoch")? != record.epoch
            || number("x-vlite-binding-generation")? != binding.binding_generation
            || number("x-vlite-applied-sequence")? != head.sequence
            || age_ms > bound_ms
        {
            return Err(unproven());
        }
        let challenge = self.challenge();
        let answer = text(stamp::OBSERVATION)?;
        let mut matched = None;
        for (replica, revision) in &fleet.replicas {
            let reason = reader_apply::pin_reason(replica);
            for ReaderPin {
                set_id: set, pin, ..
            } in pins
            {
                if set != &head.set_id
                    || pin.reason != reason
                    || pin.kind != PinKind::Operation
                    || !cloud_backup::valid_pin_id(&pin.id)
                {
                    continue;
                }
                let expected = stamp::probe_digest(
                    &challenge,
                    revision,
                    replica,
                    reader_apply::PinnedSet::new(set, &pin.id),
                    bound_ms,
                    headers,
                );
                if expected.as_deref() == Some(answer)
                    && matched.replace((replica, revision)).is_some()
                {
                    return Err(unproven());
                }
            }
        }
        let (replica, revision) = matched.ok_or_else(unproven)?;
        Ok(ReplicaStatus {
            replica: replica.clone(),
            app: fleet.app.clone(),
            revision: revision.clone(),
            set_id: head.set_id.clone(),
            applied_sequence: head.sequence,
            lineage: binding.lineage,
            binding_generation: binding.binding_generation,
            epoch: record.epoch,
            age_ms,
            bound_ms,
            failed: false,
        })
    }
}
