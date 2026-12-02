//! DD-009 decision 23(a): the managed transfer of `vlite-server
//! tenant-deployment`, on the lifecycle side. The lifecycle coordinator
//! (`failover_lifecycle`) runs T; this module checks, reserves, binds and
//! cancels the lifecycle operation around it.
//!
//! - `transfer-report --tenant <id>` ([`report`]) reads the target's
//!   authority record once and prints the loss report phase two publishes
//!   from such a read, with the observation's writer profile beside it and
//!   the target fields a transfer request binds. It writes nothing.
//! - `transfer --tenant <id> --request-file <file>`: [`check`] reads the
//!   authority once more and requires the `disposable-v1` marker on exactly
//!   the request's target before anything is written. The operation is then
//!   accepted, [`reserve`] takes the tenant's slot at the target's lifecycle
//!   generation and adds the control-state twin of the marker in the same
//!   compare-and-swap (the decision-23 addendum), and [`bind`] records the
//!   target (CR-S5-L1). The authority is never written.
//! - `work --operation <id>` runs [`work`]: the lifecycle entry point, steps
//!   1-6 to T, then the guard handoff.
//! - [`cancel`]: a transfer is cancelled only while its phase two never
//!   dispatched T ([`check_cancellable`], which the seal runs too), and its
//!   target's guard is fenced before the seal, so the old writer may claim
//!   again.
//!
//! The authority record and the guard live in the target's coordination
//! store, which only the command line connects (`--authority-target-file`,
//! [`Authority`]). So no HTTPS route transfers, and none cancels a transfer
//! (`transfer_cli_only`).
use super::*;
use crate::server::{
    authority::{AuthorityStore, Observed, WriterProfile},
    backup_policy, cloud_backup, cloud_recovery,
    failover::{
        self, Profile,
        operations::phase_two::lifecycle::{self, ControlSlots, Stage, TransferRun, Transferred},
    },
};
use guard::Guards;
use serde_json::{Value, json};

/// A target's coordination store as a transfer verb connected to it: its
/// authority record and lifecycle guard under `prefix`, and the store's
/// identity (`failover_lifecycle::store_id`), so `(store_id, prefix)` names
/// exactly one authority.
pub(super) struct Authority {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    store_id: String,
}

impl Authority {
    /// Connects to the store `--authority-target-file` names, with
    /// `--authority-shared-key-file`, or else the target's managed identity,
    /// never an ambient key (`connect_explicit`). The file is read before
    /// and after connecting and must not change, so the store ID derived
    /// from it names the store connected to. Blocking.
    pub(super) fn connect(
        target: &std::path::Path,
        key: Option<&std::path::Path>,
    ) -> Result<Self, String> {
        let invalid = || {
            "invalid_target: the authority target file could not be read consistently".to_owned()
        };
        let bytes = backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .ok_or_else(invalid)?;
        let sets = cloud_recovery::connect_explicit(target, key)
            .map_err(|error| format!("{}: {}", error.code, error.message))?;
        if backup_policy::read_limited(target)
            .map_err(|_| invalid())?
            .as_ref()
            != Some(&bytes)
        {
            return Err(invalid());
        }
        let parsed: cloud_backup::Target = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let store_id =
            lifecycle::store_id(&parsed).map_err(|message| format!("invalid_target: {message}"))?;
        let (store, prefix) = sets.coordination();
        Ok(Self {
            store,
            prefix,
            store_id,
        })
    }

    #[cfg(test)]
    pub(super) fn new(store: Arc<dyn ObjectStore>, prefix: &str, store_id: &str) -> Self {
        Self {
            store,
            prefix: prefix.to_owned(),
            store_id: store_id.to_owned(),
        }
    }

    fn guards(&self) -> Guards {
        Guards::new(self.store.clone(), &self.prefix)
    }

    /// `target`'s authority is this one: the same store and prefix. Two
    /// prefixes in one store are two authorities.
    pub(super) fn names(&self, target: &TargetBinding) -> Result<(), ApiError> {
        if target.authority_store_id == self.store_id && target.authority_prefix == self.prefix {
            Ok(())
        } else {
            Err(binding::target_mismatch())
        }
    }

    /// One validated read of the authority record.
    fn read(&self) -> Result<Observed, ApiError> {
        Ok(AuthorityStore::new(self.store.clone(), self.prefix.clone()).read()?)
    }
}

/// Where the lifecycle transfers recorded in `ops` keep their phase-two
/// journal: beside the operation records, in their store.
pub(super) fn journal(ops: &Operations) -> (Arc<dyn ObjectStore>, String) {
    (ops.store.clone(), format!("{}/failover/", ops.prefix))
}

fn transfer_of(intent: &Intent) -> Result<(&TargetBinding, &TransferAcknowledgement), ApiError> {
    match &intent.payload {
        Payload::Transfer {
            target,
            acknowledgement,
            ..
        } => Ok((target, acknowledgement)),
        _ => Err(state_invalid()),
    }
}

fn not_managed() -> ApiError {
    conflict(
        "transfer_target_not_managed",
        "the target's authority record carries no disposable-v1 marker, so it is not a managed DD-009 target and tenant-deployment transfer refuses it; a legacy target moves with vlite-server failover report and execute",
    )
}

/// DD-009 decision 23(a): a transfer's work and cancel act on its target's
/// coordination store, which only the command line connects.
pub(super) fn cli_only() -> ApiError {
    conflict(
        "transfer_cli_only",
        "a transfer's work and cancel act on its target's coordination store, which only the command line connects: run vlite-server tenant-deployment work or cancel --operation <id> with --authority-target-file naming that store",
    )
}

fn dispatched() -> ApiError {
    conflict(
        "transfer_dispatched",
        "T was dispatched, or may have been, so this transfer can no longer be cancelled: nothing goes back past T; read its status",
    )
}

/// `transfer-report --tenant <id>`: one read of the target's authority, the
/// loss report phase two publishes from such a read (`report_from`, with no
/// diagnostics) and its text, the observation's writer profile (outside the
/// report and its digest), and the target fields of a transfer request that
/// this read and the published control state fix. Writes nothing.
pub(super) fn report(
    objects: &Objects,
    authority: &Authority,
    tenant: &str,
) -> Result<Value, ApiError> {
    if !is_hex(tenant, 32) {
        return Err(invalid("--tenant must be a 32-hex tenant ID"));
    }
    let observed = authority.read()?;
    let report = failover::report_from(&observed, None, None)
        .map_err(|_| ApiError::from(crate::server::authority::AuthorityError::Invalid))?;
    let profile = Profile::of(&observed.record);
    let snapshot = objects.read_published()?.map(|(snapshot, _)| snapshot);
    let entry = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.lifecycle(tenant));
    let generation = match entry {
        Some(entry) => entry.generation.checked_add(1).ok_or_else(state_invalid)?,
        None => 1,
    };
    let reserved = matches!(entry.map(|entry| &entry.slot), Some(Slot::Reserved { .. }));
    let routed = snapshot
        .as_ref()
        .is_some_and(|snapshot| snapshot.record_for(tenant).is_some());
    let (profile, next_step) = match profile {
        Profile::Managed => (
            "disposable-v1",
            "submit tenant-deployment transfer with this report's report_id, epoch and revision as its acknowledgement and this target, then run tenant-deployment work on it",
        ),
        Profile::Legacy => (
            "legacy",
            "this is not a managed DD-009 target: tenant-deployment transfer refuses it (transfer_target_not_managed); a legacy target moves with vlite-server failover report and execute",
        ),
    };
    Ok(json!({
        "text": report.render_for(Profile::of(&observed.record)),
        "report": report,
        "profile": profile,
        "target": {
            "installation_id": observed.record.installation_id,
            "scope_id": observed.record.scope_id,
            "lineage": observed.record.lineage,
            "authority_store_id": authority.store_id,
            "authority_prefix": authority.prefix,
            "lifecycle_generation": DecimalU64::from(generation),
        },
        "tenant": {"routed": routed, "reserved": reserved},
        "next_step": next_step,
    }))
}

/// DD-009 decision 23 addendum: one transfer invocation's single read of
/// its target's authority showed the `disposable-v1` marker on exactly the
/// request's target. Only [`check`] makes one, and the reservation that
/// adds the control-state twin of the marker ([`reserve`]) needs one.
pub(super) struct MarkedTarget {
    tenant: String,
    target: TargetBinding,
}

/// Checks a transfer of `tenant` to `target` against one read of the
/// target's authority, before anything is written: `authority` must be the
/// target's store and prefix, and the record must carry the
/// `disposable-v1` marker (else `transfer_target_not_managed`) and the
/// target's installation, scope and lineage (else
/// `lifecycle_target_mismatch`).
pub(super) fn check(
    authority: &Authority,
    tenant: &str,
    target: &TargetBinding,
) -> Result<MarkedTarget, ApiError> {
    authority.names(target)?;
    let observed = authority.read()?;
    let record = &observed.record;
    if Profile::of(record) != Profile::Managed {
        return Err(not_managed());
    }
    if record.installation_id != target.installation_id
        || record.scope_id != target.scope_id
        || record.lineage != target.lineage
    {
        return Err(binding::target_mismatch());
    }
    Ok(MarkedTarget {
        tenant: tenant.to_owned(),
        target: target.clone(),
    })
}

/// Reserves `intent`'s tenant for its transfer in one control-state
/// compare-and-swap, unless the operation already holds the slot or has
/// ended. The slot must come out at the target's lifecycle generation (else
/// `lifecycle_target_mismatch`), and the same swap adds the tenant's
/// `disposable-v1` twin, which `marked` proves from this invocation's
/// read of the authority (decision-23 addendum). A tenant already marked
/// keeps its bytes; one marked with another profile refuses.
pub(super) fn reserve(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    marked: &MarkedTarget,
    now: u64,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    if marked.tenant != intent.tenant_id || marked.target != *target {
        return Err(state_invalid());
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Ok(());
    }
    lifecycle_cas(
        objects,
        now,
        |snapshot| holds(snapshot, intent).is_some(),
        |current| {
            let next = current.reserve(
                &intent.tenant_id,
                &intent.operation_id,
                Kind::Transfer,
                &intent.request_digest,
            )?;
            if next
                .lifecycle(&intent.tenant_id)
                .map(|entry| DecimalU64::from(entry.generation))
                != Some(target.lifecycle_generation)
            {
                return Err(binding::target_mismatch());
            }
            next.mark_writer_profile(
                &intent.tenant_id,
                &intent.operation_id,
                WriterProfile::DisposableV1,
            )
        },
    )
    .map(drop)
}

/// Records `intent`'s target as its reservation's binding (CR-S5-L1),
/// over the guard of `authority`, unless the operation has ended.
pub(super) fn bind(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Ok(());
    }
    ops.bind_target(
        objects,
        &authority.guards(),
        &intent.tenant_id,
        &intent.operation_id,
        target,
    )
    .map(drop)
}

/// One `work` invocation of the transfer `intent` as actuator `attempt`:
/// the lifecycle entry point (`failover_lifecycle::transfer`) over the
/// production slot port `slots`. `authority` must be the target's.
pub(super) fn work(
    slots: ControlSlots<'_>,
    ops: &Operations,
    authority: &Authority,
    intent: &Intent,
    attempt: &str,
) -> Result<Transferred, ApiError> {
    let (target, acknowledgement) = transfer_of(intent)?;
    authority.names(target)?;
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    lifecycle::transfer(TransferRun {
        slots,
        operations: ops.clone(),
        journal: journal(ops),
        authority: authority.store.clone(),
        store_id: authority.store_id.clone(),
        tenant: intent.tenant_id.clone(),
        operation_id: intent.operation_id.clone(),
        principal: intent.principal.clone(),
        attempt: attempt.to_owned(),
        target: target.clone(),
        acknowledgement: acknowledgement.clone(),
    })
}

/// Records T in the transfer's operation journal, settled with its receipt
/// digest: one step of the attempt that claimed it, fenced, naming the
/// authority and the phase-two operation. A retry finds it settled.
pub(super) fn record(
    ops: &Operations,
    intent: &Intent,
    authority: &Authority,
    transferred: &Transferred,
) -> Result<(), ApiError> {
    let action = Action {
        resource: format!("authority:{}/{}", authority.store_id, authority.prefix),
        operation: "transfer".to_owned(),
        request_digest: transferred.phase_two_id.clone(),
        destructive: true,
    };
    let sequence = match ops.record_fenced(&intent.operation_id, &transferred.fence, &action)? {
        Decision::Dispatch(sequence) | Decision::Reconcile(sequence) => sequence,
        Decision::Settled(_) => return Ok(()),
    };
    ops.settle_fenced(
        &intent.operation_id,
        &transferred.fence,
        sequence,
        &transferred.receipt,
    )
}

/// Where the transfer `intent`'s phase two stands, read from its journal
/// only (`failover_lifecycle::stage`).
pub(super) fn stage(ops: &Operations, intent: &Intent) -> Result<Stage, ApiError> {
    let (target, _) = transfer_of(intent)?;
    let (store, prefix) = journal(ops);
    lifecycle::stage(
        store,
        &prefix,
        &intent.principal,
        &intent.operation_id,
        target,
    )
}

/// The transfer `intent`'s phase two for the CLI status (read-only), or
/// `None` for another kind.
pub(super) fn view(ops: &Operations, intent: &Intent) -> Result<Option<Value>, ApiError> {
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Ok(None);
    };
    let (store, prefix) = journal(ops);
    lifecycle::view(
        store,
        &prefix,
        &intent.principal,
        &intent.operation_id,
        target,
    )
    .map(Some)
}

/// DD-009 decision 23(a): a transfer seals `Cancelled` only while its phase
/// two never dispatched T (decision 13: nothing goes back past T). Every
/// other kind passes.
pub(super) fn check_cancellable(ops: &Operations, intent: &Intent) -> Result<(), ApiError> {
    if intent.kind() != Kind::Transfer {
        return Ok(());
    }
    if stage(ops, intent)?.dispatched() {
        return Err(dispatched());
    }
    Ok(())
}

/// DD-009 decision 23(a): cancels the transfer `intent` from the command
/// line. Its phase two must not show a dispatch before cancellation is
/// requested, nor when read again after the request. A dispatch journals
/// `Reconciling` before its last owner check, which now refuses, so one
/// that the second read does not show can no longer land T. Then the
/// target's guard is fenced (the operation's hold is released, or its
/// bound version superseded), so the old writer can claim again, and the
/// operation is sealed (the seal reads the phase two again) and its slot
/// released. A transfer that sealed `Cancelled` before completes its fence
/// and release; any other ending refuses.
pub(super) fn cancel(
    ops: &Operations,
    objects: &Objects,
    authority: &Authority,
    intent: &Intent,
    now: u64,
) -> Result<(), ApiError> {
    let (target, _) = transfer_of(intent)?;
    authority.names(target)?;
    match ops.terminal(&intent.operation_id)? {
        Some(Terminal {
            outcome: TerminalOutcome::Cancelled,
            ..
        }) => {}
        Some(_) => return Err(ended()),
        None => {
            check_cancellable(ops, intent)?;
            request_cancel(ops, objects, intent, now)?;
            check_cancellable(ops, intent)?;
        }
    }
    if let Some(binding) = ops.binding(&intent.operation_id)? {
        authority.guards().fence(
            &intent.tenant_id,
            &intent.operation_id,
            binding.guard_bound.as_deref(),
        )?;
    }
    ops.release(objects, intent, now).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cloud_backup::AuthMode::{EmulatorSharedKey, ManagedIdentity};

    fn target(
        account: &str,
        coordination: Option<&str>,
        endpoint: Option<&str>,
        auth: cloud_backup::AuthMode,
    ) -> cloud_backup::Target {
        cloud_backup::Target {
            account: account.into(),
            container: "vlite-data".into(),
            coordination_container: coordination.map(Into::into),
            prefix: "tenants/a/".into(),
            endpoint: endpoint.map(Into::into),
            auth,
            client_id: None,
        }
    }

    /// DD-009 decision 23(a), condition 1: one coordination store has one
    /// ID: lower-case scheme and host, no default port, no trailing slash,
    /// and the account's public endpoint when the target names none.
    #[test]
    fn dd009_a_coordination_store_has_one_canonical_id() {
        let public = "https://vlitetarget.blob.core.windows.net";
        let emulator = "http://localhost:10000/devstoreaccount1";
        for (target, id) in [
            (
                target("vlitetarget", Some("vlite-coord"), None, ManagedIdentity),
                format!("{public}/vlite-coord"),
            ),
            (
                target(
                    "vlitetarget",
                    Some("vlite-coord"),
                    Some("https://vlitetarget.blob.core.windows.net/"),
                    ManagedIdentity,
                ),
                format!("{public}/vlite-coord"),
            ),
            (
                target("vlitetarget", None, None, ManagedIdentity),
                format!("{public}/vlite-data"),
            ),
            (
                target(
                    "devstoreaccount1",
                    Some("coord"),
                    Some("HTTP://LocalHost:10000/devstoreaccount1/"),
                    EmulatorSharedKey,
                ),
                format!("{emulator}/coord"),
            ),
            (
                target(
                    "devstoreaccount1",
                    Some("coord"),
                    Some("http://127.0.0.1:80/devstoreaccount1"),
                    EmulatorSharedKey,
                ),
                "http://127.0.0.1/devstoreaccount1/coord".to_owned(),
            ),
        ] {
            assert_eq!(lifecycle::store_id(&target).unwrap(), id, "{target:?}");
        }
    }

    /// DD-009 decision 23(a), condition 1: a transfer verb connects exactly
    /// the target file it is given, through `connect_explicit`: managed
    /// identity, or the given key for an emulator target, never an ambient
    /// one. The coordination prefix is the target's, beside the store ID.
    #[test]
    fn dd009_a_transfer_verb_connects_only_the_target_file_it_is_given() {
        let directory = tempfile::tempdir().unwrap();
        let write = |name: &str, value: Value| {
            let path = directory.path().join(name);
            std::fs::write(&path, value.to_string()).unwrap();
            path
        };
        let managed = write(
            "managed.json",
            json!({"account": "vlitetarget", "container": "vlite-data",
                "coordination_container": "vlite-coord", "prefix": "tenants/a/"}),
        );
        let emulator = write(
            "emulator.json",
            json!({"account": "devstoreaccount1", "container": "vlite-data",
                "coordination_container": "coord", "prefix": "p/",
                "endpoint": "HTTP://LocalHost:10000/devstoreaccount1/",
                "auth": "emulator_shared_key"}),
        );
        let key = directory.path().join("key");
        std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
        let connected = Authority::connect(&managed, None).unwrap();
        assert_eq!(
            (connected.store_id.as_str(), connected.prefix.as_str()),
            (
                "https://vlitetarget.blob.core.windows.net/vlite-coord",
                "tenants/a/"
            )
        );
        let connected = Authority::connect(&emulator, Some(&key)).unwrap();
        assert_eq!(
            (connected.store_id.as_str(), connected.prefix.as_str()),
            ("http://localhost:10000/devstoreaccount1/coord", "p/")
        );
        assert!(Authority::connect(&managed, Some(&key)).is_err());
        assert!(Authority::connect(&emulator, None).is_err());
        let error = Authority::connect(&directory.path().join("missing.json"), None)
            .err()
            .unwrap();
        assert!(error.starts_with("invalid_target"), "{error}");
    }
}
