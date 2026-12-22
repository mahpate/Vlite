//! Correlation only. A match never issues a lease or proves complete coverage.
use super::*;
use crate::server::{cloud_backup, reader_apply, reader_staleness as stamp};
use axum::http::{HeaderMap, StatusCode};
use cloud_backup::{AuthMode, ReaderPin, Target, azure};

/// The tenant archive an Active probe reads, opened only from the accepted
/// binding: its account, data and effective coordination containers, prefix
/// and target generation. A caller cannot supply the store.
pub(in crate::server::tenant_provisioning) struct ArchiveReads {
    sets: Sets,
    binding: Binding,
}

impl ArchiveReads {
    /// `client_id` is the controller's own identity selection, as for its
    /// other tenant-archive access; never the reader's or the Reader-only ARM
    /// observer's. Only the account's default endpoint is accepted.
    pub(in crate::server::tenant_provisioning) fn connect(
        binding: &Binding,
        client_id: Option<String>,
    ) -> Result<Self, ApiError> {
        let target = approved(binding, client_id);
        let sets = azure::connect(&target, None).map_err(|_| unproven())?;
        Ok(Self {
            sets,
            binding: binding.clone(),
        })
    }

    /// Test only: the approved containers and prefix through a loopback
    /// Azurite. Only the transport, its account and authentication change.
    #[cfg(test)]
    pub(in crate::server::tenant_provisioning) fn loopback(
        binding: &Binding,
        endpoint: &str,
        key: Vec<u8>,
    ) -> Result<Self, ApiError> {
        let target = approved(binding, None);
        let url = reqwest::Url::parse(endpoint).map_err(|_| unproven())?;
        if target.validate().is_err()
            || url.scheme() != "http"
            || url.host_str() != Some("127.0.0.1")
            || url.path() != "/devstoreaccount1"
        {
            return Err(unproven());
        }
        let emulator = Target {
            account: "devstoreaccount1".into(),
            endpoint: Some(endpoint.into()),
            auth: AuthMode::EmulatorSharedKey,
            ..target
        };
        let sets = azure::connect_with(&emulator, Some(key), azure::IdentitySource::Imds)
            .map_err(|_| unproven())?;
        Ok(Self {
            sets,
            binding: binding.clone(),
        })
    }

    /// Refuses, before any read or signature, a source opened for anything
    /// but this binding's archive and target generation.
    pub(super) fn bound(&self, binding: &Binding) -> Result<&Sets, ApiError> {
        if self.binding != *binding {
            return Err(unproven());
        }
        Ok(&self.sets)
    }

    /// The archive and generation actually read, not a caller's label.
    pub(super) fn serving(
        &self,
        (authority, replicas): (authority::Record, Vec<ReplicaStatus>),
    ) -> ServingState {
        let archive = &self.binding.archive;
        ServingState {
            archive: ArchiveScope {
                account: archive.account.clone(),
                container: archive.container.clone(),
                coordination_container: archive.coordination_container.clone(),
                prefix: archive.prefix.clone(),
            },
            target_generation: self.binding.target_generation,
            authority,
            replicas,
        }
    }
}

/// The approved archive as a managed-identity target at the account's
/// default endpoint; [`azure::connect`] validates it.
pub(super) fn approved(binding: &Binding, client_id: Option<String>) -> Target {
    let archive = &binding.archive;
    Target {
        account: archive.account.clone(),
        container: archive.container.clone(),
        coordination_container: archive.coordination_container.clone(),
        prefix: archive.prefix.clone(),
        endpoint: None,
        auth: AuthMode::ManagedIdentity,
        client_id,
    }
}

fn remaining(
    started: Duration,
    bound_ms: u64,
    issued: u64,
    expires: u64,
    wall: u64,
) -> Result<Duration, ApiError> {
    if !(issued..expires).contains(&wall) {
        return Err(unproven());
    }
    let elapsed = monotonic()
        .and_then(|t| t.checked_sub(started))
        .ok_or_else(unproven)?;
    let left = Duration::from_millis(bound_ms)
        .checked_sub(elapsed)
        .ok_or_else(unproven)?;
    Ok(left.min(Duration::from_millis(expires - wall)))
}

#[test]
fn origin_discovery_spends_both_the_credential_and_freshness_budgets() {
    let budget = |wall| remaining(Duration::from_millis(200), 1000, 4000, 6000, wall);
    set_clock_for_test(Some(1100));
    assert_eq!(budget(4900).unwrap(), Duration::from_millis(100));
    assert_eq!(budget(5999).unwrap(), Duration::from_millis(1));
    assert!(budget(6000).is_err());
    assert!(budget(3999).is_err());
    set_clock_for_test(Some(1200));
    assert_eq!(budget(5000).unwrap(), Duration::ZERO);
    for finish in [Some(1201), Some(199), None] {
        set_clock_for_test(finish);
        assert!(budget(5000).is_err());
    }
}

impl Request {
    pub(super) fn challenge(&self) -> String {
        cloud_backup::sha_hex(self.nonce())
    }

    /// Pending diagnostics only, never an observation of a routed tenant.
    pub(in crate::server::tenant_provisioning) fn probe_fleet(
        &self,
        fleet: &PlatformFleet,
        sets: &Sets,
        mut get: impl FnMut(&str) -> Result<(StatusCode, HeaderMap), ApiError>,
    ) -> Result<(authority::Record, Vec<ReplicaStatus>), ApiError> {
        let challenge = self.challenge();
        self.sweep(fleet, sets, &challenge, None, || get(&challenge))
    }

    /// Inspect an installed reader while its writer-only route is reserved
    /// for this change. Only the ARM-confirmed HTTPS transport receives the
    /// diagnostic envelope; a caller cannot redirect it through a callback.
    /// Authority and pins are read only through `reads` opened for this
    /// binding's archive and target generation.
    pub(in crate::server::tenant_provisioning) fn probe_active(
        &self,
        fleet: &PlatformFleet,
        reads: &ArchiveReads,
        ops: &Operations,
        objects: &Objects,
        signer: &ValidatorSigner,
        transport: &https::Transport<'_>,
    ) -> Result<ServingState, ApiError> {
        let sets = reads.bound(&self.binding)?;
        let started = monotonic().ok_or_else(unproven)?;
        let b = &self.binding;
        let (snapshot, etag) = objects.read()?;
        let intent = ops.load(&b.operation)?.intent;
        let fence = Fence {
            attempt: b.attempt.clone(),
            epoch: b.fence,
        };
        b.check(&intent, &fence)?;
        ops.holds(&b.operation, &fence)?;
        let route = snapshot.record_for(&b.tenant).ok_or_else(unproven)?;
        b.route(route)?;
        let journal = ops.journal(&b.operation)?;
        let raw_plan = plan(&journal).ok_or_else(unproven)?;
        let change = ReaderPlan::parse(raw_plan).ok_or_else(unproven)?;
        let target = Route {
            reader: Some(b.endpoint.clone()),
            ..route.clone()
        };
        if etag.trim().is_empty()
            || signer.signer.metadata().active_kid != ValidatorSigner::kid_for(&b.tenant)
            || !writer_only(route, &intent, b.lineage, b.epoch.ok_or_else(unproven)?)
            || change.endpoint.as_ref() != Some(&b.endpoint)
            || change.target != control_state::route_digest(&target)
            || !control_state::reader_withdrawn(route, &change.planned, &b.endpoint)
            || (change.readers().next().is_none()
                && change.planned != control_state::route_digest(route))
            || !matches!(holds(&snapshot, &intent), Some(Slot::Reserved {
                kind: Kind::SetReaders, request_digest, cancellation_requested: false,
                receipt: None, expected_route: Some(held), ..
            }) if request_digest == &b.request_digest && held == &change.planned)
        {
            return Err(unproven());
        }
        let create = ops.load(&b.create_operation)?.intent;
        let delivery = ops.delivered(&b.create_operation)?;
        let now = crate::server::serve_mode::unix_ms();
        let grant = validator_bound(
            ops,
            &snapshot,
            &create,
            &delivery.credential_id,
            b.lineage,
            now,
        )?;
        seed::custody::delivery::check_installer_grant(&snapshot, &create, &grant)?;
        let (coordination, prefix) = sets.coordination();
        let store = authority::AuthorityStore::new(coordination, prefix);
        let (binding, resolved, verified) =
            Binding::resolve_reader(ops, objects, &intent, &b.attempt, Some(sets))?;
        let enrollment = verified
            .as_ref()
            .map(|verified| reader_inputs::CredentialEnrollment {
                port: sets,
                verified,
            });
        let anchor = installed_reader_anchor(ops, objects, &intent, raw_plan, enrollment)?;
        if binding != *b || verified.is_some() != anchor.1.successor.is_some() {
            return Err(unproven());
        }
        let archive = || {
            let Some(verified) = &verified else {
                return seed::install::archive_witness(&store, &create, b.lineage)
                    .map_err(|_| unproven());
            };
            // A managed reader must still serve the claim that was activated
            // and enrolled. Head progress before this sweep is permitted.
            verified.reverify(sets)?;
            let owner = anchor
                .1
                .successor
                .as_ref()
                .ok_or_else(unproven)?
                .check_enrollment(reader_inputs::CredentialEnrollment {
                    port: sets,
                    verified,
                })?;
            reader_inputs::Materialization::of(ops, &b.operation, &resolved)
                .confirm_enrollment(ops, verified, None)?;
            let observed = store.read()?;
            if observed.etag.trim().is_empty()
                || observed.etag != verified.binding().authority_etag
                || observed.record.revision != verified.binding().authority_revision
                || observed.record.installation_id != seed::install::installation_id(&create)
                || observed.record.scope_id != b.tenant
                || observed.record.lineage != cloud_backup::lineage_hex(b.lineage)
                || Some(observed.record.epoch) != b.epoch
            {
                return Err(unproven());
            }
            Ok((observed, owner))
        };
        let before = archive()?;
        sets.installed_manifest(&before.0.record)
            .map_err(|_| unproven())?;
        let generation = snapshot.generation();
        let raw = self.challenge();
        let expected = projection::active_challenge(
            &raw,
            generation,
            &projection::source_digest(&snapshot),
            route,
            &grant.id,
        );
        let claims = signer.claims(&grant, &route.audience, generation, now);
        let expires = grant.expires.min(claims.exp);
        let current = || {
            if ops.delivered(&b.create_operation)? != delivery {
                return Err(unproven());
            }
            let current_etag = objects.read()?.1;
            ops.holds(&b.operation, &fence)?;
            if current_etag != etag {
                return Err(unproven());
            }
            remaining(
                started,
                b.staleness_bound_ms,
                now,
                expires,
                crate::server::serve_mode::unix_ms(),
            )
        };
        current()?;
        let token = signer
            .signer
            .sign_reader_probe(&claims, &expected)
            .map_err(|_| unproven())?;
        let result = self.sweep(fleet, sets, &expected, Some(&before.0), || {
            current()?;
            transport.get(b, &raw, &token, current)
        })?;
        transport.origin(b)?;
        if installed_reader_anchor(ops, objects, &intent, raw_plan, enrollment)? != anchor
            || plan(&ops.journal(&b.operation)?) != Some(raw_plan)
            || archive()? != before
        {
            return Err(unproven());
        }
        current()?;
        within_bounds(&result.1, Some(started))?;
        Ok(reads.serving(result))
    }

    /// One bounded sweep. A duplicate reply cannot cover a missing replica;
    /// retry the whole observation with a new nonce rather than mixing sweeps.
    fn sweep(
        &self,
        fleet: &PlatformFleet,
        sets: &Sets,
        expected: &str,
        installed: Option<&authority::Observed>,
        mut get: impl FnMut() -> Result<(StatusCode, HeaderMap), ApiError>,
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
            || installed.is_some_and(|observed| *observed != before)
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
        let mut responders = BTreeSet::new();
        let mut replicas = Vec::with_capacity(count);
        // An ingress may repeat a backend. Bound the work without assuming
        // a distribution or letting a duplicate renew the first observation.
        for _ in 0..count * 6 {
            let (status, headers) = get()?;
            let replica = self.check_probe(fleet, record, &pins, status, &headers, expected)?;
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
        challenge: &str,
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
                    challenge,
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
